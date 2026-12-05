use crate::{Opts, Result};
use bollard::{
    Docker,
    auth::DockerCredentials,
    models::{ContainerCreateBody, EndpointSettings, HealthStatusEnum, NetworkConnectRequest},
    query_parameters::{
        CreateContainerOptions, CreateImageOptions, InspectContainerOptions, InspectImageOptions,
        RemoveContainerOptions, RenameContainerOptions, StartContainerOptions,
        StopContainerOptions,
    },
};
use futures_util::TryStreamExt;
use serde_json::{Map, Value, json};
use std::time::Duration;

pub fn image_ref(image: &str) -> Option<(String, String)> {
    if image.contains('@') || image.starts_with("sha256:") {
        return None;
    }
    let (repo, tag) = match image.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => (repo, tag),
        _ => (image, "latest"),
    };
    Some((repo.into(), tag.into()))
}

pub async fn pull(
    docker: &Docker,
    repo: &str,
    tag: &str,
    platform: &str,
    credentials: Option<DockerCredentials>,
) -> Result<String> {
    let options = CreateImageOptions {
        from_image: Some(repo.into()),
        tag: Some(tag.into()),
        platform: platform.into(),
        ..Default::default()
    };
    docker
        .create_image(Some(options), None, credentials)
        .try_collect::<Vec<_>>()
        .await?;
    let image = docker
        .inspect_image(&format!("{repo}:{tag}"), None::<InspectImageOptions>)
        .await?;
    Ok(image.id.unwrap_or_default())
}

pub async fn update(
    docker: &Docker,
    opts: &Opts,
    c: &Value,
    image: &Value,
    zero_downtime: bool,
) -> Result<()> {
    let id = c["Id"].as_str().unwrap_or_default();
    let name = c["Name"]
        .as_str()
        .unwrap_or_default()
        .trim_start_matches('/');
    let (body, networks) = spec(c, image)?;

    if zero_downtime && can_overlap(c) {
        let new = launch(docker, opts, &format!("{name}-eyeball-new"), body, networks).await?;
        tokio::time::sleep(Duration::from_secs(opts.overlap)).await;
        stop(docker, opts, id).await?;
        docker
            .remove_container(id, None::<RemoveContainerOptions>)
            .await?;
        docker
            .rename_container(&new, RenameContainerOptions { name: name.into() })
            .await?;
        return Ok(());
    }
    if zero_downtime {
        eprintln!("{name}: fixed host ports or static IPs prevent overlap, using stop-first");
    }

    stop(docker, opts, id).await?;
    let backup = RenameContainerOptions {
        name: format!("{name}-eyeball-old"),
    };
    let result = match docker.rename_container(id, backup).await {
        Ok(()) => launch(docker, opts, name, body, networks).await,
        Err(e) => Err(e.into()),
    };
    match result {
        Ok(_) => Ok(docker
            .remove_container(id, None::<RemoveContainerOptions>)
            .await?),
        Err(e) => {
            let original = RenameContainerOptions { name: name.into() };
            let _ = docker.rename_container(id, original).await;
            docker
                .start_container(id, None::<StartContainerOptions>)
                .await?;
            Err(e)
        }
    }
}

async fn stop(docker: &Docker, opts: &Opts, id: &str) -> Result<()> {
    let options = StopContainerOptions {
        t: Some(opts.stop_timeout),
        signal: None,
    };
    docker.stop_container(id, Some(options)).await?;
    Ok(())
}

async fn launch(
    docker: &Docker,
    opts: &Opts,
    name: &str,
    body: ContainerCreateBody,
    networks: Vec<(String, EndpointSettings)>,
) -> Result<String> {
    let options = CreateContainerOptions {
        name: Some(name.into()),
        ..Default::default()
    };
    let id = docker.create_container(Some(options), body).await?.id;
    let result = async {
        for (network, endpoint) in networks {
            let request = NetworkConnectRequest {
                container: id.clone(),
                endpoint_config: Some(endpoint),
            };
            docker.connect_network(&network, request).await?;
        }
        docker
            .start_container(&id, None::<StartContainerOptions>)
            .await?;
        wait_ready(docker, &id, opts.health_timeout).await
    }
    .await;
    if result.is_err() {
        let force = RemoveContainerOptions {
            force: true,
            ..Default::default()
        };
        let _ = docker.remove_container(&id, Some(force)).await;
    }
    result.map(|_| id)
}

async fn wait_ready(docker: &Docker, id: &str, timeout: u64) -> Result<()> {
    for _ in 0..timeout.max(1) {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let state = docker
            .inspect_container(id, None::<InspectContainerOptions>)
            .await?
            .state
            .unwrap_or_default();
        if state.running != Some(true) {
            return Err("new container exited".into());
        }
        match state.health.and_then(|h| h.status) {
            Some(HealthStatusEnum::STARTING) => continue,
            Some(HealthStatusEnum::UNHEALTHY) => return Err("new container is unhealthy".into()),
            _ => return Ok(()),
        }
    }
    Err("new container did not become healthy in time".into())
}

fn spec(
    c: &Value,
    image: &Value,
) -> Result<(ContainerCreateBody, Vec<(String, EndpointSettings)>)> {
    let id = c["Id"].as_str().unwrap_or_default();
    let short = id.get(..12).unwrap_or(id);
    let mut config = c["Config"].as_object().cloned().unwrap_or_default();
    strip_defaults(&mut config, image);
    if config.get("Hostname").and_then(Value::as_str) == Some(short) {
        config.remove("Hostname");
    }
    let mut body = Value::Object(config);
    body["HostConfig"] = host_config(c);
    let mut networks = networks(c);
    if !networks.is_empty() {
        let (name, endpoint) = networks.remove(0);
        let mut endpoints = Map::new();
        endpoints.insert(name, endpoint);
        body["NetworkingConfig"] = json!({ "EndpointsConfig": endpoints });
    }
    let networks = networks
        .into_iter()
        .map(|(n, e)| Ok((n, serde_json::from_value(e)?)))
        .collect::<Result<_>>()?;
    Ok((serde_json::from_value(body)?, networks))
}

fn strip_defaults(config: &mut Map<String, Value>, image: &Value) {
    config.retain(|key, value| match (value, image.get(key)) {
        (Value::Object(v), Some(Value::Object(d))) => {
            v.retain(|k, x| d.get(k) != Some(x));
            true
        }
        (Value::Array(v), Some(Value::Array(d))) if key == "Env" => {
            v.retain(|x| !d.contains(x));
            true
        }
        (v, Some(d)) => *v != *d,
        _ => true,
    });
}

fn host_config(c: &Value) -> Value {
    let mut host = c["HostConfig"].clone();
    let mut volumes: Vec<(&str, &str)> = c["Mounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["Type"] == "volume")
        .filter_map(|m| Some((m["Destination"].as_str()?, m["Name"].as_str()?)))
        .collect();
    for mount in host["Mounts"].as_array_mut().into_iter().flatten() {
        let target = mount["Target"].as_str().unwrap_or_default().to_string();
        if let Some(i) = volumes.iter().position(|(dest, _)| *dest == target) {
            let (_, name) = volumes.remove(i);
            if mount["Type"] == "volume" && mount["Source"].as_str().unwrap_or_default().is_empty()
            {
                mount["Source"] = name.into();
            }
        }
    }
    let mut binds = host["Binds"].as_array().cloned().unwrap_or_default();
    for (dest, name) in volumes {
        if !binds
            .iter()
            .any(|b| b.as_str().and_then(|b| b.split(':').nth(1)) == Some(dest))
        {
            binds.push(format!("{name}:{dest}").into());
        }
    }
    host["Binds"] = binds.into();
    host
}

fn networks(c: &Value) -> Vec<(String, Value)> {
    let id = c["Id"].as_str().unwrap_or_default();
    let short = id.get(..12).unwrap_or(id);
    let primary = match c["HostConfig"]["NetworkMode"].as_str() {
        Some("default") => "bridge",
        mode => mode.unwrap_or_default(),
    };
    let mut networks: Vec<(String, Value)> = c["NetworkSettings"]["Networks"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, endpoint)| {
            let mut keep = Map::new();
            for key in ["IPAMConfig", "Links", "Aliases", "DriverOpts", "GwPriority"] {
                if !endpoint[key].is_null() {
                    keep.insert(key.into(), endpoint[key].clone());
                }
            }
            if let Some(Value::Array(aliases)) = keep.get_mut("Aliases") {
                aliases.retain(|a| a != short);
            }
            (name.clone(), Value::Object(keep))
        })
        .collect();
    networks.sort_by_key(|(name, _)| name != primary);
    networks
}

pub fn can_overlap(c: &Value) -> bool {
    let fixed_port = c["HostConfig"]["PortBindings"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(_, bindings)| bindings.as_array().into_iter().flatten())
        .any(|b| !matches!(b["HostPort"].as_str(), None | Some("") | Some("0")));
    let static_ip = c["NetworkSettings"]["Networks"]
        .as_object()
        .into_iter()
        .flatten()
        .any(|(_, e)| {
            ["IPv4Address", "IPv6Address"]
                .iter()
                .any(|k| !e["IPAMConfig"][k].as_str().unwrap_or_default().is_empty())
        });
    !fixed_port && !static_ip
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs() {
        let r = |s| image_ref(s).map(|(a, b)| format!("{a} {b}"));
        assert_eq!(r("nginx").as_deref(), Some("nginx latest"));
        assert_eq!(r("nginx:1.27").as_deref(), Some("nginx 1.27"));
        assert_eq!(
            r("localhost:5000/app").as_deref(),
            Some("localhost:5000/app latest")
        );
        assert_eq!(
            r("localhost:5000/app:v2").as_deref(),
            Some("localhost:5000/app v2")
        );
        assert_eq!(r("nginx@sha256:abc"), None);
        assert_eq!(r("sha256:abc"), None);
    }

    #[test]
    fn image_defaults_are_dropped() {
        let mut config = json!({
            "Env": ["PATH=/usr/bin", "FOO=bar"],
            "Labels": {"from.image": "1", "com.docker.compose.service": "web"},
            "Cmd": ["serve"],
            "Entrypoint": ["/custom"],
            "Image": "app",
        })
        .as_object()
        .cloned()
        .unwrap();
        let image = json!({
            "Env": ["PATH=/usr/bin"],
            "Labels": {"from.image": "1"},
            "Cmd": ["serve"],
            "Entrypoint": ["/entry"],
        });
        strip_defaults(&mut config, &image);
        assert_eq!(
            Value::Object(config),
            json!({
                "Env": ["FOO=bar"],
                "Labels": {"com.docker.compose.service": "web"},
                "Entrypoint": ["/custom"],
                "Image": "app",
            })
        );
    }

    #[test]
    fn volumes_are_kept() {
        let c = json!({
            "HostConfig": {
                "Binds": ["/srv:/srv:ro"],
                "Mounts": [{"Type": "volume", "Target": "/cache"}],
            },
            "Mounts": [
                {"Type": "bind", "Destination": "/srv"},
                {"Type": "volume", "Name": "abc", "Destination": "/cache"},
                {"Type": "volume", "Name": "def", "Destination": "/data"},
            ],
        });
        let host = host_config(&c);
        assert_eq!(host["Binds"], json!(["/srv:/srv:ro", "def:/data"]));
        assert_eq!(host["Mounts"][0]["Source"], "abc");
    }

    #[test]
    fn endpoints_are_filtered() {
        let c = json!({
            "Id": "0123456789abcdef",
            "HostConfig": {"NetworkMode": "front"},
            "NetworkSettings": {"Networks": {
                "back": {"IPAddress": "10.0.0.2", "Aliases": null},
                "front": {"Aliases": ["web", "0123456789ab"], "MacAddress": "x", "NetworkID": "n"},
            }},
        });
        let n = networks(&c);
        assert_eq!(n[0], ("front".into(), json!({"Aliases": ["web"]})));
        assert_eq!(n[1], ("back".into(), json!({})));
    }

    #[test]
    fn overlap() {
        let ports = |p: &str| json!({"HostConfig": {"PortBindings": {"80/tcp": [{"HostIp": "", "HostPort": p}]}}});
        assert!(can_overlap(&json!({})));
        assert!(can_overlap(&ports("")));
        assert!(!can_overlap(&ports("8080")));
        let ip = json!({"NetworkSettings": {"Networks": {"n": {"IPAMConfig": {"IPv4Address": "10.0.0.5"}}}}});
        assert!(!can_overlap(&ip));
    }
}
