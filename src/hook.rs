use crate::{Opts, cycle};
use bollard::Docker;
use std::{io, net::SocketAddr, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

const MAX_HEAD: usize = 8192;
const MAX_BODY: u64 = 1024;
const MAX_NAME: usize = 128;
const READ_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Status {
    Ok,
    Failed,
    BadRequest,
    Unauthorized,
    NotFound,
    MethodNotAllowed,
    TooLarge,
}

impl Status {
    fn code(self) -> u16 {
        match self {
            Status::Ok => 200,
            Status::Failed => 500,
            Status::BadRequest => 400,
            Status::Unauthorized => 401,
            Status::NotFound => 404,
            Status::MethodNotAllowed => 405,
            Status::TooLarge => 413,
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Failed => "Internal Server Error",
            Status::BadRequest => "Bad Request",
            Status::Unauthorized => "Unauthorized",
            Status::NotFound => "Not Found",
            Status::MethodNotAllowed => "Method Not Allowed",
            Status::TooLarge => "Content Too Large",
        }
    }

    fn headers(self) -> &'static str {
        match self {
            Status::Unauthorized => "WWW-Authenticate: Bearer\r\n",
            Status::MethodNotAllowed => "Allow: POST\r\n",
            _ => "",
        }
    }

    fn body(self) -> &'static str {
        match self {
            Status::Ok => "ok\n",
            Status::Failed => "failed\n",
            Status::BadRequest => "bad request\n",
            Status::Unauthorized => "unauthorized\n",
            Status::NotFound => "not found\n",
            Status::MethodNotAllowed => "method not allowed\n",
            Status::TooLarge => "request too large\n",
        }
    }
}

#[derive(Debug, PartialEq)]
struct Request<'a> {
    method: &'a str,
    path: &'a str,
    bearer: Option<&'a str>,
}

pub async fn accept(listener: Option<&TcpListener>) -> io::Result<(TcpStream, SocketAddr)> {
    match listener {
        Some(listener) => listener.accept().await,
        None => std::future::pending().await,
    }
}

pub async fn serve(docker: &Docker, opts: &Opts, mut stream: TcpStream, peer: SocketAddr) {
    let token = opts.token.as_deref().unwrap_or_default();
    let status = match receive(&mut stream, peer, token).await {
        Ok(only) => {
            println!(
                "webhook: update requested for {}",
                only.as_deref().unwrap_or("all containers")
            );
            if cycle(docker, opts, only.as_deref()).await {
                Status::Ok
            } else {
                Status::Failed
            }
        }
        Err(status) => status,
    };
    let _ = stream.write_all(response(status).as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn receive(
    stream: &mut (impl AsyncRead + Unpin),
    peer: SocketAddr,
    token: &str,
) -> Result<Option<String>, Status> {
    let result = match timeout(READ_TIMEOUT, read_head(stream)).await {
        Ok(head) => head.and_then(|head| decide(&parse(&head)?, token)),
        Err(_) => Err(Status::BadRequest),
    };
    if let Err(status) = &result {
        eprintln!("webhook: rejected request from {peer} ({})", status.code());
    }
    result
}

async fn read_head(stream: &mut (impl AsyncRead + Unpin)) -> Result<String, Status> {
    let mut buf = Vec::new();
    let mut chunk = [0; 1024];
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return String::from_utf8(buf[..end].to_vec()).map_err(|_| Status::BadRequest);
        }
        if buf.len() >= MAX_HEAD {
            return Err(Status::BadRequest);
        }
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return Err(Status::BadRequest),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

fn parse(head: &str) -> Result<Request<'_>, Status> {
    let mut lines = head.split("\r\n");
    let mut start = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(path), Some(version), None) =
        (start.next(), start.next(), start.next(), start.next())
    else {
        return Err(Status::BadRequest);
    };
    if !version.starts_with("HTTP/1.") {
        return Err(Status::BadRequest);
    }
    let mut bearer = None;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(Status::BadRequest)?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("authorization") {
            bearer = value
                .split_once(' ')
                .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
                .map(|(_, credentials)| credentials.trim());
        } else if name.eq_ignore_ascii_case("content-length") {
            let length: u64 = value.parse().map_err(|_| Status::BadRequest)?;
            if length > MAX_BODY {
                return Err(Status::TooLarge);
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(Status::BadRequest);
        }
    }
    Ok(Request {
        method,
        path,
        bearer,
    })
}

fn decide(request: &Request, token: &str) -> Result<Option<String>, Status> {
    let authorized = !token.is_empty()
        && request
            .bearer
            .is_some_and(|given| token_matches(given, token));
    if !authorized {
        return Err(Status::Unauthorized);
    }
    let target = route(request.path).ok_or(Status::NotFound)?;
    if request.method != "POST" {
        return Err(Status::MethodNotAllowed);
    }
    Ok(target.map(String::from))
}

fn route(path: &str) -> Option<Option<&str>> {
    let path = path.split('?').next().unwrap_or_default();
    match path.strip_prefix("/update")? {
        "" => Some(None),
        rest => {
            let name = rest.strip_prefix('/')?;
            valid_name(name).then_some(Some(name))
        }
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn token_matches(given: &str, expected: &str) -> bool {
    let difference = given
        .bytes()
        .zip(expected.bytes())
        .fold(0, |acc, (a, b)| acc | (a ^ b));
    given.len() == expected.len() && difference == 0
}

fn response(status: Status) -> String {
    let body = status.body();
    format!(
        "HTTP/1.1 {} {}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{body}",
        status.code(),
        status.reason(),
        body.len(),
        status.headers(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef";

    fn head(method: &str, path: &str, headers: &[&str]) -> String {
        let mut lines = vec![format!("{method} {path} HTTP/1.1")];
        lines.extend(headers.iter().map(|h| h.to_string()));
        lines.join("\r\n")
    }

    fn outcome(head: &str) -> Result<Option<String>, Status> {
        decide(&parse(head)?, TOKEN)
    }

    #[test]
    fn request_is_parsed() {
        let h = head(
            "POST",
            "/update/web",
            &[
                "Host: example.com",
                "authorization: bearer  secret ",
                "Content-Length: 0",
            ],
        );
        assert_eq!(
            parse(&h),
            Ok(Request {
                method: "POST",
                path: "/update/web",
                bearer: Some("secret"),
            })
        );
        let plain = head("POST", "/update", &["Authorization: Basic abc"]);
        assert_eq!(parse(&plain).unwrap().bearer, None);
    }

    #[test]
    fn malformed_requests_are_rejected() {
        assert_eq!(parse("POST /update"), Err(Status::BadRequest));
        assert_eq!(parse("POST /update FTP/1.0"), Err(Status::BadRequest));
        assert_eq!(
            parse("POST /update HTTP/1.1 extra"),
            Err(Status::BadRequest)
        );
        assert_eq!(
            parse(&head("POST", "/update", &["no colon here"])),
            Err(Status::BadRequest)
        );
        assert_eq!(
            parse(&head("POST", "/update", &["Content-Length: abc"])),
            Err(Status::BadRequest)
        );
        assert_eq!(
            parse(&head("POST", "/update", &["Content-Length: 1025"])),
            Err(Status::TooLarge)
        );
        assert!(parse(&head("POST", "/update", &["Content-Length: 1024"])).is_ok());
        assert_eq!(
            parse(&head("POST", "/update", &["Transfer-Encoding: chunked"])),
            Err(Status::BadRequest)
        );
    }

    #[test]
    fn routes() {
        assert_eq!(route("/update"), Some(None));
        assert_eq!(route("/update?x=1"), Some(None));
        assert_eq!(route("/update/web"), Some(Some("web")));
        assert_eq!(route("/update/shop-web_1.v2"), Some(Some("shop-web_1.v2")));
        assert_eq!(route("/update/"), None);
        assert_eq!(route("/update/a/b"), None);
        assert_eq!(route("/update/we%20b"), None);
        assert_eq!(route("/updatefoo"), None);
        assert_eq!(route("/"), None);
        assert_eq!(
            route(&format!("/update/{}", "a".repeat(128)))
                .flatten()
                .map(str::len),
            Some(128)
        );
        assert_eq!(route(&format!("/update/{}", "a".repeat(129))), None);
    }

    #[test]
    fn tokens() {
        assert!(token_matches(TOKEN, TOKEN));
        assert!(!token_matches(TOKEN, "0123456789abcdeX"));
        assert!(!token_matches("0123456789abcde", TOKEN));
        assert!(!token_matches("0123456789abcdef0", TOKEN));
        assert!(!token_matches("", TOKEN));
    }

    #[test]
    fn decisions() {
        let auth = format!("Authorization: Bearer {TOKEN}");
        assert_eq!(outcome(&head("POST", "/update", &[&auth])), Ok(None));
        assert_eq!(
            outcome(&head("POST", "/update/web", &[&auth])),
            Ok(Some("web".into()))
        );
        assert_eq!(
            outcome(&head("POST", "/update", &[])),
            Err(Status::Unauthorized)
        );
        assert_eq!(
            outcome(&head("POST", "/update", &["Authorization: Bearer wrong"])),
            Err(Status::Unauthorized)
        );
        assert_eq!(
            outcome(&head("GET", "/nothing", &[])),
            Err(Status::Unauthorized)
        );
        assert_eq!(
            outcome(&head("POST", "/nothing", &[&auth])),
            Err(Status::NotFound)
        );
        assert_eq!(
            outcome(&head("GET", "/update", &[&auth])),
            Err(Status::MethodNotAllowed)
        );
        assert_eq!(
            decide(
                &parse(&head("POST", "/update", &["Authorization: Bearer "])).unwrap(),
                ""
            ),
            Err(Status::Unauthorized)
        );
    }

    #[test]
    fn responses() {
        let ok = response(Status::Ok);
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(ok.contains("Content-Length: 3\r\n"));
        assert!(ok.ends_with("\r\n\r\nok\n"));
        assert!(response(Status::Unauthorized).contains("WWW-Authenticate: Bearer\r\n"));
        assert!(response(Status::MethodNotAllowed).contains("Allow: POST\r\n"));
        assert!(response(Status::Failed).starts_with("HTTP/1.1 500 "));
    }

    #[tokio::test]
    async fn head_is_read_up_to_the_blank_line() {
        let mut input: &[u8] = b"POST /update HTTP/1.1\r\nHost: x\r\n\r\nbody";
        assert_eq!(
            read_head(&mut input).await.as_deref(),
            Ok("POST /update HTTP/1.1\r\nHost: x")
        );
        let mut cut: &[u8] = b"POST /update HTTP/1.1\r\nHost: x\r\n";
        assert_eq!(read_head(&mut cut).await, Err(Status::BadRequest));
        let long = format!("POST /update HTTP/1.1\r\nX: {}", "a".repeat(MAX_HEAD));
        let mut endless = long.as_bytes();
        assert_eq!(read_head(&mut endless).await, Err(Status::BadRequest));
    }
}
