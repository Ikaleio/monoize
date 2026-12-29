use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[test]
fn classifies_public_and_non_public_ip_ranges() {
    for blocked in [
        "0.0.0.0",
        "10.0.0.1",
        "100.64.0.1",
        "100.100.100.200",
        "127.0.0.1",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.254",
        "192.0.0.1",
        "192.0.2.1",
        "192.88.99.1",
        "192.168.1.1",
        "198.18.0.1",
        "198.51.100.1",
        "203.0.113.1",
        "224.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
        "64:ff9b::7f00:1",
        "fc00::1",
        "fd12:3456:789a::1",
        "fe80::1",
        "ff02::1",
        "2001::1",
        "2001:db8::1",
        "2002:7f00:1::",
    ] {
        let ip: IpAddr = blocked.parse().unwrap();
        assert!(!is_public_ip(ip), "expected {blocked} to be non-public");
    }

    for public in [
        "1.1.1.1",
        "8.8.8.8",
        "100.63.255.254",
        "100.128.0.1",
        "172.15.255.254",
        "172.32.0.1",
        "192.167.1.1",
        "::ffff:1.1.1.1",
        "2606:4700:4700::1111",
        "2001:4860:4860::8888",
    ] {
        let ip: IpAddr = public.parse().unwrap();
        assert!(is_public_ip(ip), "expected {public} to be public");
    }
}

#[test]
fn validates_and_matches_allowlist_entries() {
    let policy = SsrfPolicy::compile(
        true,
        &[
            "100.64.0.0/10".into(),
            "127.0.0.1:9000".into(),
            "[::1]:9001".into(),
            "*.minio.internal".into(),
            "localhost:8188".into(),
        ],
    )
    .unwrap();
    assert!(policy.matches_ip("100.100.1.2".parse().unwrap()));
    assert!(policy.matches_ip("::ffff:100.100.1.2".parse().unwrap()));
    assert!(!policy.matches_ip("127.0.0.1".parse().unwrap()));
    assert!(policy.matches_host("127.0.0.1", 9000));
    assert!(!policy.matches_host("127.0.0.1", 40550));
    assert!(policy.matches_host("::1", 9001));
    assert!(policy.matches_host("bucket.minio.internal", 80));
    assert!(!policy.matches_host("minio.internal", 80));
    assert!(policy.matches_host("localhost", 8188));
    assert!(!policy.matches_host("localhost", 8080));

    for invalid in [
        "",
        "http://127.0.0.1",
        "minio.internal/path",
        "10.0.0.0/99",
        "localhost:0",
        "localhost:99999",
        "user@localhost",
    ] {
        assert!(
            SsrfPolicy::compile(true, &[invalid.into()]).is_err(),
            "expected '{invalid}' to be rejected"
        );
    }
}

async fn spawn_one_shot_http(response: &'static [u8]) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let _ = stream.write_all(response).await;
        }
    });
    addr
}

#[tokio::test]
async fn blocks_loopback_and_redirects_unless_allowlisted_or_disabled() {
    let secret_srv = spawn_one_shot_http(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
    let url = format!("http://{secret_srv}/img.png");

    let default_client = UntrustedHttpClient::from_policy(SsrfPolicy::default()).unwrap();
    let err = default_client
        .get(&url, Duration::from_secs(2), "*/*")
        .await
        .unwrap_err();
    assert!(err.contains("blocked by anti-SSRF policy"), "{err}");

    let port_allowed = SsrfPolicy::compile(true, &[secret_srv.to_string()]).unwrap();
    let allowed_client = UntrustedHttpClient::from_policy(port_allowed).unwrap();
    let resp = allowed_client
        .get(&url, Duration::from_secs(2), "*/*")
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);

    // A redirect from an allowlisted port to a non-allowlisted loopback port is still blocked.
    let blocked_target =
        spawn_one_shot_http(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nsecret").await;
    let redirect_resp = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://{blocked_target}/secret\r\nContent-Length: 0\r\n\r\n"
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let _ = stream.write_all(redirect_resp.as_bytes()).await;
        }
    });
    let hop_policy = SsrfPolicy::compile(true, &[redirect_addr.to_string()]).unwrap();
    let hop_client = UntrustedHttpClient::from_policy(hop_policy).unwrap();
    let hop_err = hop_client
        .get(
            &format!("http://{redirect_addr}/start"),
            Duration::from_secs(2),
            "*/*",
        )
        .await
        .unwrap_err();
    assert!(hop_err.contains("blocked by anti-SSRF policy"), "{hop_err}");

    // Turning off anti-SSRF allows the redirect target through.
    let disabled_client = UntrustedHttpClient::from_policy(SsrfPolicy::disabled()).unwrap();
    let bypassed = disabled_client
        .get(
            &format!("http://{blocked_target}/secret"),
            Duration::from_secs(2),
            "*/*",
        )
        .await
        .unwrap();
    assert_eq!(bypassed.status().as_u16(), 200);
}
