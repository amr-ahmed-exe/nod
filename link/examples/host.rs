use nod_link::{Host, HostConfig};
use qrcode::{QrCode, render::svg};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let [_, port, token, folder] = &env::args().collect::<Vec<_>>()[..] else {
        return Err("usage: host <nod port> <owner key file> <folder>".into());
    };
    let folder = PathBuf::from(folder);
    let endpoint = nod_link::endpoint(nod_link::load_key(&folder.join("computer.key"))?).await?;
    tokio::time::timeout(Duration::from_secs(20), endpoint.online())
        .await
        .map_err(|_| "Could not reach a relay. Check the internet connection.")?;
    let host = Host::start(
        endpoint,
        HostConfig {
            port: port.parse()?,
            token: fs::read_to_string(token)?.trim().to_string(),
            devices: folder.join("devices.json"),
        },
    )?;
    invite(&host, &folder)?;
    println!("The pairing code is in {}", folder.display());
    let mut known = host.devices().len();
    let mut seconds = 0;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let now = host.devices().len();
        if now != known {
            println!("paired devices: {now}");
            known = now;
            invite(&host, &folder)?;
        }
        seconds += 1;
        if seconds % 5 == 0 {
            for (id, route) in host.routes() {
                println!("{} {}", id.fmt_short(), route);
            }
        }
    }
}

fn invite(host: &Host, folder: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let code = host.invite(Duration::from_secs(12 * 60 * 60)).to_string();
    let image = QrCode::new(&code)?
        .render::<svg::Color>()
        .min_dimensions(360, 360)
        .build();
    fs::write(folder.join("code.svg"), image)?;
    fs::write(folder.join("code.txt"), &code)?;
    Ok(())
}
