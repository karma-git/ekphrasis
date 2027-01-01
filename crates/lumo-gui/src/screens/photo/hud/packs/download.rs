//! The shared picker is the only entry point for this opt-in download.
use super::{blocking, pack, Pack, Res};
use lumo_core::store::Root;
use reqwest::{redirect::Policy, Client, StatusCode};
use std::time::Duration;

// The pinned v1 asset is published under its original immutable URL.
const URL: &str =
    "https://media.andrewhorbach.com/after-hours-media/ekphrasis/hud/v1/Anna-HUD.ekpack";
pub(super) const SHA256: &str = "34351ef70bd6bfd890ffb006adcfb3e3e5af5ac4686aa82687de71cdbba34bd2";
const SIZE: usize = 9_457_868;

pub(super) async fn download(root: Root) -> Res<Pack> {
    fetch(root, URL, SIZE, SHA256, Duration::from_secs(90)).await
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "HUD pack download timed out.".into()
    } else {
        "HUD pack download failed. Check your connection.".into()
    }
}

async fn fetch(root: Root, url: &str, size: usize, sha256: &str, timeout: Duration) -> Res<Pack> {
    if root.offline {
        return Err("Network access is disabled. Import a local HUD pack instead.".into());
    }
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout);
    #[cfg(test)]
    let client = client.no_proxy();
    let mut response = client
        .build()
        .map_err(network_error)?
        .get(url)
        .send()
        .await
        .map_err(network_error)?;
    if response.status() != StatusCode::OK {
        return Err(format!(
            "HUD pack download failed (HTTP {}).",
            response.status()
        ));
    }
    if response.content_length().is_some_and(|n| n != size as u64) {
        return Err("Unexpected HUD pack download size.".into());
    }
    let mut bytes = Vec::with_capacity(size);
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if chunk.len() > size - bytes.len() {
            return Err("HUD pack download exceeded the size limit.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.len() != size {
        return Err("Incomplete HUD pack download.".into());
    }
    let pin = sha256.to_owned();
    blocking(move || pack::import_bytes(&root, &bytes, Some(&pin))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::test_pack;
    use lumo_core::testing::test_root;
    use lumo_imaging::hud::pack::Sticker;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    const TIMEOUT: Duration = Duration::from_secs(5);

    // One request per listener. Closing the connection also exercises downloads
    // with no advertised length.
    async fn serve(headers: &str, body: &[u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/pack", listener.local_addr().unwrap());
        let reply = [headers.as_bytes(), b"\r\n\r\n", body].concat();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut lines = BufReader::new(&mut socket).lines();
            while let Some(line) = lines.next_line().await.unwrap() {
                if line.is_empty() {
                    break;
                }
            }
            socket.write_all(&reply).await.unwrap();
        });
        url
    }

    #[tokio::test]
    async fn download_matches_local_import_and_reopens_offline() {
        let temp = test_root();
        let mut root = Root::new(temp.path());
        let bytes = test_pack();
        let original = test_root();
        let expected = pack::import_bytes(&Root::new(original.path()), &bytes, None).unwrap();
        let url = serve("HTTP/1.1 200 OK", &bytes).await;
        let installed = fetch(root.clone(), &url, bytes.len(), &expected.id, TIMEOUT)
            .await
            .unwrap();
        assert_eq!(installed, expected);

        // A second download and a local import must resolve to the same copy.
        let headers = format!("HTTP/1.1 200 OK\r\nContent-Length: {}", bytes.len());
        let url = serve(&headers, &bytes).await;
        assert_eq!(
            fetch(root.clone(), &url, bytes.len(), &expected.id, TIMEOUT)
                .await
                .unwrap(),
            installed
        );
        let path = temp.path().join("copy.lumopack");
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(pack::import(&root, &path).unwrap(), installed);
        std::fs::remove_file(path).unwrap();

        root.offline = true;
        assert_eq!(
            pack::catalog(&root).unwrap(),
            std::slice::from_ref(&installed)
        );
        let sticker = Sticker::new(&installed, &installed.assets[0]);
        assert_eq!(
            sticker.thumbnail(&root).unwrap().get_pixel(0, 0).0,
            [255, 0, 0, 255]
        );
        assert!(download(root).await.unwrap_err().contains("disabled"));
    }

    #[tokio::test]
    async fn rejects_wrong_pin_before_parsing_or_installing() {
        let temp = test_root();
        let root = Root::new(temp.path());
        for body in [test_pack(), b"corrupt ZIP".to_vec()] {
            let url = serve("HTTP/1.1 200 OK", &body).await;
            let error = fetch(root.clone(), &url, body.len(), SHA256, TIMEOUT)
                .await
                .unwrap_err();
            assert!(error.contains("SHA-256 mismatch"), "{error}");
        }
        assert!(pack::catalog(&root).unwrap().is_empty());
    }

    #[tokio::test]
    async fn bounds_declared_and_streamed_sizes_and_rejects_redirects() {
        let temp = test_root();
        let root = Root::new(temp.path());
        for (headers, body, message) in [
            ("HTTP/1.1 200 OK\r\nContent-Length: 9", "", "size"),
            (
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked",
                "2\r\nab\r\n3\r\ncde\r\n0\r\n\r\n",
                "size limit",
            ),
            ("HTTP/1.1 200 OK", "abc", "Incomplete"),
            ("HTTP/1.1 302 Found\r\nLocation: /other", "", "302"),
        ] {
            let url = serve(headers, body.as_bytes()).await;
            let error = fetch(root.clone(), &url, 4, SHA256, TIMEOUT)
                .await
                .unwrap_err();
            assert!(error.contains(message), "{error}");
        }
        assert!(pack::catalog(&root).unwrap().is_empty());
    }

    #[tokio::test]
    async fn timeout_covers_stalled_body() {
        let temp = test_root();
        let root = Root::new(temp.path());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/pack", listener.local_addr().unwrap());
        let stalled = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\na")
                .await
                .unwrap();
            std::future::pending::<()>().await;
        };
        let request = fetch(root.clone(), &url, 4, SHA256, Duration::from_millis(150));
        tokio::select! {
            result = request => assert!(result.unwrap_err().contains("timed out")),
            _ = stalled => unreachable!(),
            _ = tokio::time::sleep(TIMEOUT) => panic!("missing HTTP timeout"),
        }
        assert!(pack::catalog(&root).unwrap().is_empty());
    }
}
