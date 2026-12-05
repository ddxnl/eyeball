mod auth;
mod build;
mod hook;
mod update;

use bollard::{
    Docker,
    query_parameters::{
        InspectContainerOptions, InspectImageOptions, ListContainersOptions, RemoveImageOptions,
    },
};
use clap::Parser;
use croner::Cron;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    process::exit,
    time::Duration,
};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Parser)]
#[command(version, about)]
pub struct Opts {
    /// Seconds between checks
    #[arg(
        long,
        env = "EYEBALL_INTERVAL",
        default_value_t = 86400,
        conflicts_with = "schedule"
    )]
    interval: u64,
    /// Cron expression for checks, e.g. "0 4 * * *"
    #[arg(long, env = "EYEBALL_SCHEDULE")]
    schedule: Option<Cron>,
    /// Check once and exit; exit code 1 if an update failed
    #[arg(long, env = "EYEBALL_RUN_ONCE")]
    run_once: bool,
    /// Only watch containers labelled eyeball.enable=true
    #[arg(long, env = "EYEBALL_LABEL_ENABLE")]
    label_enable: bool,
    /// Report available updates without applying them
    #[arg(long, env = "EYEBALL_MONITOR_ONLY")]
    monitor_only: bool,
    /// Remove old images after updating
    #[arg(long, env = "EYEBALL_CLEANUP")]
    cleanup: bool,
    /// Seconds to wait for a container to stop before killing it
    #[arg(long, env = "EYEBALL_STOP_TIMEOUT", default_value_t = 10)]
    stop_timeout: i32,
    /// Seconds to wait for a new container to become healthy
    #[arg(long, env = "EYEBALL_HEALTH_TIMEOUT", default_value_t = 60)]
    health_timeout: u64,
    /// Seconds both containers serve side by side in a zero-downtime update
    #[arg(long, env = "EYEBALL_OVERLAP", default_value_t = 5)]
    overlap: u64,
    /// Address for the deploy webhook, e.g. "0.0.0.0:8080"; needs --token
    #[arg(long, env = "EYEBALL_LISTEN", requires = "token")]
    listen: Option<SocketAddr>,
    /// Password the webhook expects as a Bearer token, at least 16 characters
    #[arg(
        long,
        env = "EYEBALL_TOKEN",
        hide_env_values = true,
        value_parser = long_enough
    )]
    token: Option<String>,
    /// Docker config.json with registry credentials
    #[arg(long, env = "EYEBALL_REGISTRY_AUTH", default_value = "/config.json")]
    registry_auth: PathBuf,
    /// Container names to watch (default: all)
    names: Vec<String>,
}

fn long_enough(token: &str) -> std::result::Result<String, String> {
    if token.len() < 16 {
        return Err("must be at least 16 characters".into());
    }
    Ok(token.into())
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let opts = Opts::parse();
    if opts.run_once && opts.listen.is_some() {
        eprintln!("--listen cannot be used with --run-once");
        exit(1)
    }
    let docker = match Docker::connect_with_defaults() {
        Ok(d) => d.negotiate_version().await,
        Err(e) => Err(e),
    };
    let docker = docker.unwrap_or_else(|e| {
        eprintln!("cannot connect to Docker: {e}");
        exit(1)
    });
    if opts.run_once {
        exit(if cycle(&docker, &opts, None).await {
            0
        } else {
            1
        });
    }
    let listener = match opts.listen {
        Some(addr) => {
            let listener = TcpListener::bind(addr).await.unwrap_or_else(|e| {
                eprintln!("cannot listen on {addr}: {e}");
                exit(1)
            });
            println!("webhook listening on {addr}");
            Some(listener)
        }
        None => None,
    };
    let mut term = signal(SignalKind::terminate()).expect("signal handler");
    let mut int = signal(SignalKind::interrupt()).expect("signal handler");
    let mut due = opts.schedule.is_none();
    loop {
        if due {
            cycle(&docker, &opts, None).await;
        }
        due = true;
        let wait = match &opts.schedule {
            None => Duration::from_secs(opts.interval),
            Some(cron) => {
                let now = chrono::Local::now();
                let next = cron.find_next_occurrence(&now, false).unwrap_or_else(|e| {
                    eprintln!("invalid schedule: {e}");
                    exit(1)
                });
                println!("next check at {next}");
                (next - now).to_std().unwrap_or_default()
            }
        };
        let timer = tokio::time::sleep(wait);
        tokio::pin!(timer);
        loop {
            tokio::select! {
                _ = &mut timer => break,
                _ = term.recv() => return,
                _ = int.recv() => return,
                accepted = hook::accept(listener.as_ref()) => match accepted {
                    Ok((stream, peer)) => hook::serve(&docker, &opts, stream, peer).await,
                    Err(e) => {
                        eprintln!("webhook: cannot accept connection: {e}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                },
            }
        }
    }
}

async fn cycle(docker: &Docker, opts: &Opts, only: Option<&str>) -> bool {
    let containers = match docker.list_containers(None::<ListContainersOptions>).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot list containers: {e}");
            return false;
        }
    };
    let auths = auth::load(&opts.registry_auth);
    let mut pulled = HashMap::new();
    let mut stale = HashSet::new();
    let mut ok = true;
    for container in containers {
        let labels = container.labels.unwrap_or_default();
        let name = container
            .names
            .and_then(|n| n.into_iter().next())
            .unwrap_or_default();
        let name = name.trim_start_matches('/');
        let enable = labels.get("eyeball.enable").map(String::as_str);
        if enable == Some("false")
            || (opts.label_enable && enable != Some("true"))
            || (!opts.names.is_empty() && !opts.names.iter().any(|n| n == name))
            || only.is_some_and(|only| only != name)
        {
            continue;
        }
        let id = container.id.unwrap_or_default();
        match check(docker, opts, &auths, &mut pulled, &id, name, &labels).await {
            Ok(Some(old)) => {
                stale.insert(old);
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("{name}: {e}");
                ok = false;
            }
        }
    }
    if opts.cleanup {
        for image in stale {
            if docker
                .remove_image(&image, None::<RemoveImageOptions>, None)
                .await
                .is_ok()
            {
                println!("removed image {}", short(&image));
            }
        }
    }
    build::sweep(docker).await;
    ok
}

async fn check(
    docker: &Docker,
    opts: &Opts,
    auths: &Value,
    pulled: &mut HashMap<String, String>,
    id: &str,
    name: &str,
    labels: &HashMap<String, String>,
) -> Result<Option<String>> {
    let c = serde_json::to_value(
        docker
            .inspect_container(id, None::<InspectContainerOptions>)
            .await?,
    )?;
    if c["HostConfig"]["AutoRemove"] == true {
        return Ok(None);
    }
    let Some((repo, tag)) = update::image_ref(c["Config"]["Image"].as_str().unwrap_or_default())
    else {
        return Ok(None);
    };
    let reference = format!("{repo}:{tag}");
    let current = c["Image"].as_str().unwrap_or_default();
    let image = docker
        .inspect_image(current, None::<InspectImageOptions>)
        .await?;
    let platform = [&image.os, &image.architecture, &image.variant]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("/");
    let key = format!("{reference} {platform}");
    if !pulled.contains_key(&key) {
        let service = build::Service::from_labels(labels);
        let latest = match service {
            Some(s) if s.visible() && s.builds(&opts.registry_auth)? => {
                build::rebuild(
                    docker,
                    &s,
                    &image,
                    current,
                    &repo,
                    &tag,
                    &opts.registry_auth,
                )
                .await?
            }
            s => {
                let credentials = auth::credentials(auths, &repo);
                let mount = s.filter(|s| !s.visible() && build::built_by_compose(&image));
                update::pull(docker, &repo, &tag, &platform, credentials)
                    .await
                    .map_err(|e| match mount {
                        Some(s) => {
                            format!("{e}; mount {} into eyeball to rebuild it", s.dir).into()
                        }
                        None => e,
                    })?
            }
        };
        pulled.insert(key.clone(), latest);
    }
    let latest = &pulled[&key];
    if latest == current {
        return Ok(None);
    }
    let label = |k: &str| labels.get(k).is_some_and(|v| v == "true");
    if opts.monitor_only || label("eyeball.monitor-only") {
        println!(
            "{name}: update available for {reference} ({})",
            short(latest)
        );
        return Ok(None);
    }
    let config = serde_json::to_value(image.config)?;
    update::update(docker, opts, &c, &config, label("eyeball.zero-downtime")).await?;
    println!(
        "{name}: updated {reference} {} -> {}",
        short(current),
        short(latest)
    );
    Ok(Some(current.into()))
}

fn short(id: &str) -> &str {
    let id = id.trim_start_matches("sha256:");
    id.get(..12).unwrap_or(id)
}
