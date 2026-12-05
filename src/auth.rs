use base64::{Engine, engine::general_purpose::STANDARD};
use bollard::auth::DockerCredentials;
use serde_json::Value;
use std::path::Path;

pub fn load(path: &Path) -> Value {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn registry(repo: &str) -> &str {
    match repo.split_once('/') {
        Some((host, _)) if host.contains(['.', ':']) || host == "localhost" => host,
        _ => "index.docker.io",
    }
}

pub fn credentials(config: &Value, repo: &str) -> Option<DockerCredentials> {
    let host = registry(repo);
    let (key, auth) = [
        host.to_string(),
        format!("https://{host}"),
        format!("https://{host}/v1/"),
    ]
    .into_iter()
    .find_map(|k| Some((k.clone(), config["auths"][&k]["auth"].as_str()?.to_string())))?;
    let decoded = String::from_utf8(STANDARD.decode(auth).ok()?).ok()?;
    let (user, pass) = decoded.split_once(':')?;
    Some(DockerCredentials {
        username: Some(user.into()),
        password: Some(pass.into()),
        serveraddress: Some(key),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn registry_host() {
        assert_eq!(registry("nginx"), "index.docker.io");
        assert_eq!(registry("library/nginx"), "index.docker.io");
        assert_eq!(registry("ghcr.io/a/b"), "ghcr.io");
        assert_eq!(registry("localhost:5000/app"), "localhost:5000");
        assert_eq!(registry("localhost/app"), "localhost");
    }

    #[test]
    fn lookup() {
        let config = json!({"auths": {
            "https://index.docker.io/v1/": {"auth": STANDARD.encode("hub:secret")},
            "ghcr.io": {"auth": STANDARD.encode("me:token:with:colons")},
        }});
        let hub = credentials(&config, "acme/app").unwrap();
        assert_eq!(hub.username.as_deref(), Some("hub"));
        assert_eq!(hub.password.as_deref(), Some("secret"));
        let ghcr = credentials(&config, "ghcr.io/me/app").unwrap();
        assert_eq!(ghcr.password.as_deref(), Some("token:with:colons"));
        assert!(credentials(&config, "quay.io/x/y").is_none());
        assert!(credentials(&Value::Null, "nginx").is_none());
    }
}
