use sha2::{Digest, Sha256};
use std::io::Read;

pub fn sha256_file(path: &str) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    // 1 MiB — model files are multi-GB, and the previous 64 KiB buffer meant
    // 16x more read() syscalls than necessary. Heap-allocated rather than a
    // stack array since this runs on a spawn_blocking thread of unknown
    // stack size.
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn hashes_known_content() {
        let dir = std::env::temp_dir().join("pidroid-sha-test");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.txt");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            super::sha256_file(p.to_str().unwrap()).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
