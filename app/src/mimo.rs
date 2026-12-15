use aes_gcm::aead::{Aead, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

pub const NAME: &str = "mimo";
const PLATFORM: &str = "https://platform.xiaomimimo.com";
const SPKI_PREFIX: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x6e, 0x03, 0x21, 0x00];

pub struct Granted {
    pub key: String,
    pub base_url: Option<String>,
}

fn key_name() -> String {
    let path = crate::config::dir().join("mimo-key-name");
    if let Ok(n) = std::fs::read_to_string(&path)
        && !n.trim().is_empty()
    {
        return n.trim().to_string();
    }
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    let name = format!("vouy-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>());
    let _ = std::fs::write(&path, &name);
    name
}

pub fn decrypt(secret: &x25519_dalek::StaticSecret, sealed: &str) -> Result<serde_json::Value, String> {
    let bytes = URL_SAFE_NO_PAD.decode(sealed.trim().trim_end_matches('=')).map_err(|_| "MiMo sent an unreadable reply")?;
    if bytes.len() < 32 + 12 + 16 {
        return Err("MiMo sent an unreadable reply".into());
    }
    let mut eph = [0u8; 32];
    eph.copy_from_slice(&bytes[..32]);
    let shared = secret.diffie_hellman(&x25519_dalek::PublicKey::from(eph));
    use sha2_legacy::Digest;
    let key = sha2_legacy::Sha256::digest(shared.as_bytes());
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(&key).map_err(|_| "MiMo sent an unreadable reply")?;
    let plain = cipher.decrypt(aes_gcm::Nonce::from_slice(&bytes[32..44]), &bytes[44..]).map_err(|_| "MiMo sent an unreadable reply")?;
    serde_json::from_slice(&plain).map_err(|_| "MiMo sent an unreadable reply".into())
}

fn query_param(line: &str, name: &str) -> Option<String> {
    let path = line.split_whitespace().nth(1)?;
    let query = path.split_once('?')?.1;
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == name).then(|| v.replace("%3D", "=").replace("%2B", "+").replace("%2F", "/"))
    })
}

pub fn sign_in() -> Result<Granted, String> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|_| "Could not start the sign-in")?;
    let secret = x25519_dalek::StaticSecret::from(seed);
    let public = x25519_dalek::PublicKey::from(&secret);
    let mut spki = SPKI_PREFIX.to_vec();
    spki.extend_from_slice(public.as_bytes());
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|_| "Could not start the sign-in")?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://localhost:{port}/");
    let url = format!(
        "{PLATFORM}/authorize?pk={}&redirect_uri={}&kn=mimocode&key_name={}",
        URL_SAFE_NO_PAD.encode(&spki),
        redirect.replace(':', "%3A").replace('/', "%2F"),
        key_name()
    );
    crate::config::reveal(std::path::Path::new(&url));
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline {
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        let _ = BufReader::new(&stream).read_line(&mut line);
        let Some(sealed) = query_param(&line, "u") else {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            continue;
        };
        let result = decrypt(&secret, &sealed);
        let status = if result.is_ok() { "status=success" } else { "status=error&message=decrypt_failed" };
        let _ = stream.write_all(format!("HTTP/1.1 302 Found\r\nLocation: {PLATFORM}/authorize/callback?{status}\r\nContent-Length: 0\r\n\r\n").as_bytes());
        let v = result?;
        let key = v["sk"].as_str().filter(|k| !k.is_empty()).ok_or("MiMo did not send a key. Check that your account has the API platform turned on.")?;
        return Ok(Granted { key: key.into(), base_url: v["url"].as_str().filter(|u| u.starts_with("https://")).map(str::to_string) });
    }
    Err("Sign-in timed out".into())
}

#[cfg(test)]
mod tests {
    use aes_gcm::aead::{Aead, KeyInit};
    use base64::Engine;

    #[test]
    fn opens_a_sealed_reply() {
        let me = x25519_dalek::StaticSecret::from([7u8; 32]);
        let eph = x25519_dalek::StaticSecret::from([9u8; 32]);
        let eph_pub = x25519_dalek::PublicKey::from(&eph);
        let shared = eph.diffie_hellman(&x25519_dalek::PublicKey::from(&me));
        use sha2_legacy::Digest;
        let key = sha2_legacy::Sha256::digest(shared.as_bytes());
        let nonce = [3u8; 12];
        let sealed = aes_gcm::Aes256Gcm::new_from_slice(&key).unwrap().encrypt(aes_gcm::Nonce::from_slice(&nonce), br#"{"sk":"k1","uid":"u","url":"https://api.xiaomimimo.com/v1"}"#.as_ref()).unwrap();
        let mut all = eph_pub.as_bytes().to_vec();
        all.extend_from_slice(&nonce);
        all.extend_from_slice(&sealed);
        let v = super::decrypt(&me, &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(all)).unwrap();
        assert_eq!(v["sk"], "k1");
        assert_eq!(super::query_param("GET /?u=abc HTTP/1.1", "u").as_deref(), Some("abc"));
    }
}
