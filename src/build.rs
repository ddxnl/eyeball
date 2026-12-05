use crate::Result;
use bollard::{
    Docker,
    models::ImageInspect,
    query_parameters::{
        InspectImageOptions, ListImagesOptions, RemoveImageOptions, TagImageOptions,
    },
};
use serde_json::Value;
use std::{collections::HashMap, path::Path, process::Command};

pub struct Service {
    project: String,
    pub dir: String,
    files: Vec<String>,
    name: String,
}

impl Service {
    pub fn from_labels(labels: &HashMap<String, String>) -> Option<Self> {
        let label = |key: &str| {
            labels
                .get(&format!("com.docker.compose.{key}"))
                .filter(|v| !v.is_empty())
                .cloned()
        };
        Some(Self {
            project: label("project")?,
            dir: label("project.working_dir")?,
            files: label("project.config_files")?
                .split(',')
                .map(String::from)
                .collect(),
            name: label("service")?,
        })
    }

    pub fn visible(&self) -> bool {
        Path::new(&self.dir).is_dir()
    }

    pub fn builds(&self, auth: &Path) -> Result<bool> {
        let config = self.compose(&["config", "--format", "json"], auth)?;
        Ok(has_build(&serde_json::from_slice(&config)?, &self.name))
    }

    fn build(&self, auth: &Path) -> Result<()> {
        self.compose(&["build", "--pull", "--quiet", &self.name], auth)
            .map(drop)
    }

    fn args(&self, command: &[&str]) -> Vec<String> {
        let mut args = vec![
            "compose",
            "--project-name",
            &self.project,
            "--project-directory",
            &self.dir,
        ];
        for file in &self.files {
            args.extend(["--file", file]);
        }
        args.extend(command);
        args.into_iter().map(String::from).collect()
    }

    fn compose(&self, command: &[&str], auth: &Path) -> Result<Vec<u8>> {
        let mut docker = Command::new("docker");
        docker.args(self.args(command));
        if auth.is_file()
            && let Some(dir) = auth.parent()
        {
            docker.env("DOCKER_CONFIG", dir);
        }
        let verb = command.first().copied().unwrap_or_default();
        let output = docker
            .output()
            .map_err(|e| format!("docker compose {verb}: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("docker compose {verb} failed: {}", stderr.trim()).into());
        }
        Ok(output.stdout)
    }
}

pub fn built_by_compose(image: &ImageInspect) -> bool {
    image
        .config
        .as_ref()
        .and_then(|c| c.labels.as_ref())
        .is_some_and(|l| l.contains_key("com.docker.compose.service"))
}

pub async fn rebuild(
    docker: &Docker,
    service: &Service,
    old: &ImageInspect,
    current: &str,
    repo: &str,
    tag: &str,
    auth: &Path,
) -> Result<String> {
    tag_image(docker, current, repo, &keep_tag(current)).await?;
    service.build(auth)?;
    let new = docker
        .inspect_image(&format!("{repo}:{tag}"), None::<InspectImageOptions>)
        .await?;
    let id = new.id.clone().unwrap_or_default();
    if id != current && same_build(old, &new) {
        tag_image(docker, current, repo, tag).await?;
        let _ = docker
            .remove_image(&id, None::<RemoveImageOptions>, None)
            .await;
        return Ok(current.into());
    }
    Ok(id)
}

pub async fn sweep(docker: &Docker) {
    let Ok(images) = docker.list_images(None::<ListImagesOptions>).await else {
        return;
    };
    for tag in images.iter().flat_map(|i| &i.repo_tags) {
        if is_keep_tag(tag) {
            let _ = docker
                .remove_image(tag, None::<RemoveImageOptions>, None)
                .await;
        }
    }
}

async fn tag_image(docker: &Docker, image: &str, repo: &str, tag: &str) -> Result<()> {
    let options = TagImageOptions {
        repo: Some(repo.into()),
        tag: Some(tag.into()),
    };
    Ok(docker.tag_image(image, Some(options)).await?)
}

fn has_build(config: &Value, service: &str) -> bool {
    config["services"][service]["build"].is_object()
}

fn same_build(a: &ImageInspect, b: &ImageInspect) -> bool {
    content(a) == content(b)
}

fn content(image: &ImageInspect) -> ImageInspect {
    let mut config = image.config.clone();
    if let Some(labels) = config.as_mut().and_then(|c| c.labels.as_mut()) {
        labels.remove("com.docker.compose.version");
    }
    ImageInspect {
        config,
        root_fs: image.root_fs.clone(),
        created: image.created.clone(),
        os: image.os.clone(),
        architecture: image.architecture.clone(),
        variant: image.variant.clone(),
        ..Default::default()
    }
}

fn keep_tag(image: &str) -> String {
    format!("eyeball-{}", crate::short(image))
}

fn is_keep_tag(reference: &str) -> bool {
    reference
        .rsplit_once(':')
        .is_some_and(|(_, tag)| tag.starts_with("eyeball-"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bollard::models::{ImageConfig, ImageInspectRootFs};
    use serde_json::json;

    fn labels(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (format!("com.docker.compose.{k}"), v.to_string()))
            .collect()
    }

    #[test]
    fn service_from_labels() {
        let full = labels(&[
            ("project", "shop"),
            ("project.working_dir", "/srv/shop"),
            (
                "project.config_files",
                "/srv/shop/compose.yaml,/srv/shop/compose.prod.yaml",
            ),
            ("service", "web"),
        ]);
        let s = Service::from_labels(&full).unwrap();
        assert_eq!(
            s.args(&["build", "--pull", "--quiet", "web"]),
            [
                "compose",
                "--project-name",
                "shop",
                "--project-directory",
                "/srv/shop",
                "--file",
                "/srv/shop/compose.yaml",
                "--file",
                "/srv/shop/compose.prod.yaml",
                "build",
                "--pull",
                "--quiet",
                "web",
            ]
        );
        let mut partial = full.clone();
        partial.remove("com.docker.compose.project.working_dir");
        assert!(Service::from_labels(&partial).is_none());
        partial = full;
        partial.insert("com.docker.compose.service".into(), String::new());
        assert!(Service::from_labels(&partial).is_none());
    }

    #[test]
    fn build_section() {
        let config = json!({"services": {
            "web": {"build": {"context": "/srv/shop", "dockerfile": "Dockerfile"}, "image": "shop-web"},
            "db": {"image": "postgres:17"},
        }});
        assert!(has_build(&config, "web"));
        assert!(!has_build(&config, "db"));
        assert!(!has_build(&config, "missing"));
    }

    #[test]
    fn same_content_with_new_id() {
        let image = |id: &str, layer: &str| ImageInspect {
            id: Some(id.into()),
            created: Some("2026-12-01T10:00:00Z".into()),
            config: Some(ImageConfig {
                cmd: Some(vec!["serve".into()]),
                labels: Some(HashMap::from([(
                    "com.docker.compose.version".into(),
                    id.into(),
                )])),
                ..Default::default()
            }),
            root_fs: Some(ImageInspectRootFs {
                typ: "layers".into(),
                layers: Some(vec![layer.into()]),
            }),
            ..Default::default()
        };
        assert!(same_build(
            &image("sha256:aaa", "sha256:1"),
            &image("sha256:bbb", "sha256:1")
        ));
        assert!(!same_build(
            &image("sha256:aaa", "sha256:1"),
            &image("sha256:bbb", "sha256:2")
        ));
    }

    #[test]
    fn keep_tags() {
        let tag = keep_tag("sha256:708acdebc4b666821853074f6ced9965");
        assert_eq!(tag, "eyeball-708acdebc4b6");
        assert!(is_keep_tag(&format!("shop-web:{tag}")));
        assert!(is_keep_tag("localhost:5000/shop/web:eyeball-708acdebc4b6"));
        assert!(!is_keep_tag("shop-web:latest"));
        assert!(!is_keep_tag("localhost:5000/eyeball-web:2"));
    }
}
