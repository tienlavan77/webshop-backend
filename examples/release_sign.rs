//! Offline signing helper with a reusable owner-only raw Minisign key.
//! Công cụ ký offline với khóa Minisign raw dùng lại, chỉ owner đọc được.
use minisign::{KeyPair, PublicKey, SecretKey};
use std::{
    fs::{self, OpenOptions},
    io::{Cursor, Write},
    path::Path,
};

/// Initialize a key outside the repo or sign a file using an existing key pair.
/// Khởi tạo khóa ngoài repo hoặc ký file bằng cặp khóa đã có.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str){
        Some("init") if args.len()==4=>{
            let pair=KeyPair::generate_unencrypted_keypair()?;
            let path=Path::new(&args[2]);
            if path.starts_with(std::env::current_dir()?){return Err("Signing key must stay outside repository".into());}
            use std::os::unix::fs::OpenOptionsExt;
            let mut file=OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
            file.write_all(&pair.sk.to_bytes())?;file.sync_all()?;
            let mut public=OpenOptions::new().write(true).create_new(true).open(&args[3])?;
            public.write_all(pair.pk.to_base64().as_bytes())?;
        }
        Some("sign") if args.len()==6=>{
            use std::os::unix::fs::MetadataExt;
            if fs::metadata(&args[2])?.mode()&0o077!=0{return Err("Private key must be mode 0600".into());}
            let sk=SecretKey::from_bytes(&fs::read(&args[2])?)?;
            let pk=PublicKey::from_base64(fs::read_to_string(&args[3])?.trim())?;
            let data=fs::read(&args[4])?;
            let sig=minisign::sign(Some(&pk),&sk,Cursor::new(&data),Some("Webshop release"),Some("Webshop release"))?;
            let public=minisign_verify::PublicKey::from_base64(&pk.to_base64())?;
            let encoded=sig.to_string();
            public.verify(&data,&minisign_verify::Signature::decode(&encoded)?,false)?;
            fs::write(&args[5],encoded)?;
        }
        _=>return Err("Usage: release_sign init PRIVATE_RAW PUBLIC_BASE64 | sign PRIVATE_RAW PUBLIC_BASE64 INPUT SIGNATURE".into())
    }
    Ok(())
}
