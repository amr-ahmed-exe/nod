use super::health::workspace_network;
use super::{DockerTransport, LABEL_MANAGED_BY};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use std::time::Duration;

pub const HOSTS: [&str; 16] = [
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "pypi.org",
    "files.pythonhosted.org",
    "crates.io",
    "index.crates.io",
    "static.crates.io",
    "rubygems.org",
    "index.rubygems.org",
    "repo.maven.apache.org",
    "repo1.maven.org",
    "api.nuget.org",
    "repo.packagist.org",
    "repo.hex.pm",
    "hex.pm",
    "pub.dev",
];

const PROXY_SCRIPT: &str = include_str!("../../assets/registry-proxy.py");
const PROXY_ALIAS: &str = "nod-registry-proxy";
const PROXY_PORT: &str = "3128";
const PROXY_LABEL: &str = "io.nod.registry-proxy";
const SCRIPT_ENVIRONMENT: [&str; 6] = [
    "NPM_CONFIG_IGNORE_SCRIPTS=true",
    "YARN_ENABLE_SCRIPTS=false",
    "PIP_ONLY_BINARY=:all:",
    "PIP_NO_INPUT=1",
    "UV_NO_BUILD=1",
    "COMPOSER_NO_INTERACTION=1",
];

static ENSURE: Mutex<()> = Mutex::new(());

pub fn network_name(identity: &str) -> String {
    format!("nod-registry-{identity}")
}

fn proxy_name(identity: &str) -> String {
    format!("nod-registry-proxy-{identity}")
}

fn proxy_url() -> String {
    format!("http://{PROXY_ALIAS}:{PROXY_PORT}")
}

pub fn container_options(identity: &str) -> Vec<String> {
    let mut options = vec!["--network".to_string(), network_name(identity)];
    let url = proxy_url();
    for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        options.push("-e".to_string());
        options.push(format!("{name}={url}"));
    }
    for setting in SCRIPT_ENVIRONMENT {
        options.push("-e".to_string());
        options.push(setting.to_string());
    }
    options
}

fn version(image: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(PROXY_SCRIPT.as_bytes());
    digest.update(image.as_bytes());
    for host in HOSTS {
        digest.update(host.as_bytes());
    }
    digest
        .finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn quick(docker: &DockerTransport, args: &[&str]) -> Result<String, String> {
    let output = docker.run(args, Duration::from_secs(20), false)?;
    if output.success() {
        Ok(output.stdout)
    } else {
        Err(output.combined())
    }
}

fn failed(step: &str, reason: &str) -> String {
    let reason: String = reason.trim().chars().take(600).collect();
    format!("Could not prepare the package registry connection ({step}): {reason}")
}

pub fn ensure(docker: &DockerTransport, image: &str, identity: &str) -> Result<(), String> {
    let _held = ENSURE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let network = network_name(identity);
    let proxy = proxy_name(identity);
    let wanted = version(image);
    if quick(docker, &["network", "inspect", &network]).is_err() {
        quick(
            docker,
            &[
                "network",
                "create",
                "--internal",
                "--driver",
                "bridge",
                "--label",
                LABEL_MANAGED_BY,
                &network,
            ],
        )
        .map_err(|reason| failed("network", &reason))?;
    }
    let state = quick(
        docker,
        &[
            "inspect",
            "-f",
            &format!("{{{{.State.Running}}}} {{{{index .Config.Labels \"{PROXY_LABEL}\"}}}}"),
            &proxy,
        ],
    );
    let state = state.unwrap_or_default();
    if state.trim() == format!("true {wanted}") {
        return Ok(());
    }
    if state.trim() == format!("false {wanted}") && quick(docker, &["start", &proxy]).is_ok() {
        return Ok(());
    }
    let _ = docker.run(&["rm", "-f", &proxy], Duration::from_secs(20), false);
    let label = format!("{PROXY_LABEL}={wanted}");
    let mut create = vec![
        "create",
        "--name",
        &proxy,
        "--label",
        LABEL_MANAGED_BY,
        "--label",
        &label,
        "--init",
        "--network",
        &network,
        "--network-alias",
        PROXY_ALIAS,
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges:true",
        "--read-only",
        "--pids-limit",
        "128",
        "--memory",
        "128m",
        "--memory-swap",
        "128m",
        "--cpus",
        "0.5",
        "-u",
        "65534:65534",
        "--restart",
        "no",
        "--entrypoint",
        "python3",
        image,
        "-I",
        "-c",
        PROXY_SCRIPT,
        "0.0.0.0",
        PROXY_PORT,
    ];
    create.extend(HOSTS);
    quick(docker, &create).map_err(|reason| failed("proxy", &reason))?;
    let egress = workspace_network(identity);
    let started = quick(docker, &["network", "connect", &egress, &proxy])
        .and_then(|_| quick(docker, &["start", &proxy]));
    if let Err(reason) = started {
        let _ = docker.run(&["rm", "-f", &proxy], Duration::from_secs(20), false);
        return Err(failed("start", &reason));
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn python_for_tests() -> Option<&'static str> {
    use std::process::{Command, Stdio};
    ["python3", "python"].into_iter().find(|name| {
        Command::new(name)
            .args(["-c", "import asyncio, ipaddress"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::process::{Child, Command, Stdio};

    struct Proxy(Child, u16);

    impl Drop for Proxy {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn start(python: &str, hosts: &[&str]) -> Proxy {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let mut child = Command::new(python)
            .args(["-I", "-c", PROXY_SCRIPT, "127.0.0.1", &port.to_string()])
            .args(hosts)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = [0u8; 64];
        let read = child.stdout.as_mut().unwrap().read(&mut line).unwrap();
        assert!(String::from_utf8_lossy(&line[..read]).starts_with("listening"));
        Proxy(child, port)
    }

    fn connect(proxy: &Proxy) -> TcpStream {
        TcpStream::connect(("127.0.0.1", proxy.1)).unwrap()
    }

    fn ask(mut stream: TcpStream, request: &str) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer.lines().next().unwrap_or_default().to_string()
    }

    #[test]
    fn the_registry_list_holds_only_exact_registry_names() {
        assert!(HOSTS.contains(&"registry.npmjs.org"));
        assert!(HOSTS.contains(&"pypi.org") && HOSTS.contains(&"files.pythonhosted.org"));
        for host in HOSTS {
            assert!(host.contains('.') && host == host.to_ascii_lowercase());
            assert!(!host.contains(['*', '/', ':', ' ']), "{host}");
        }
        for broad in [
            "github.com",
            "githubusercontent.com",
            "storage.googleapis.com",
        ] {
            assert!(!HOSTS.iter().any(|host| host.ends_with(broad)), "{broad}");
        }
    }

    #[test]
    fn a_registry_command_gets_only_the_proxy_and_script_free_installs() {
        let options = container_options("abc").join(" ");
        assert!(options.contains("--network nod-registry-abc"));
        assert!(options.contains("HTTPS_PROXY=http://nod-registry-proxy:3128"));
        assert!(options.contains("NPM_CONFIG_IGNORE_SCRIPTS=true"));
        assert!(options.contains("YARN_ENABLE_SCRIPTS=false"));
        assert!(options.contains("PIP_ONLY_BINARY=:all:"));
        assert!(!options.contains("--network none"));
    }

    #[test]
    fn go_module_proxies_are_not_registries_because_they_fetch_from_any_host() {
        for host in HOSTS {
            assert!(!host.contains("golang"), "{host}");
        }
    }

    #[test]
    fn one_command_cannot_hold_every_connection_of_the_proxy() {
        let Some(python) = python_for_tests() else {
            eprintln!("python3 is not available here, so the proxy cap was not run");
            return;
        };
        let proxy = start(python, &["registry.npmjs.org"]);
        let held: Vec<TcpStream> = (0..12).map(|_| connect(&proxy)).collect();
        let over = connect(&proxy);
        std::thread::sleep(Duration::from_millis(500));
        let answer = ask(over, "CONNECT registry.npmjs.org:443 HTTP/1.1\r\n\r\n");
        assert!(answer.contains("503"), "{answer}");
        drop(held);
    }

    #[test]
    fn the_proxy_refuses_everything_but_https_to_a_listed_registry_that_resolves_publicly() {
        let Some(python) = python_for_tests() else {
            eprintln!("python3 is not available here, so the proxy rule was not run");
            return;
        };
        let proxy = start(python, &["localhost", "registry.npmjs.org"]);
        for request in [
            "CONNECT evil.example:443 HTTP/1.1\r\nHost: evil.example:443\r\n\r\n",
            "CONNECT registry.npmjs.org:80 HTTP/1.1\r\n\r\n",
            "CONNECT registry.npmjs.org.evil.example:443 HTTP/1.1\r\n\r\n",
            "CONNECT user@registry.npmjs.org:443 HTTP/1.1\r\n\r\n",
            "CONNECT 127.0.0.1:443 HTTP/1.1\r\n\r\n",
            "CONNECT [::1]:443 HTTP/1.1\r\n\r\n",
            "GET http://registry.npmjs.org/left-pad HTTP/1.1\r\nHost: registry.npmjs.org\r\n\r\n",
            "POST https://registry.npmjs.org/ HTTP/1.1\r\n\r\n",
            "CONNECT localhost:443 HTTP/1.1\r\n\r\n",
        ] {
            let answer = ask(connect(&proxy), request);
            assert!(answer.contains("403"), "{request:?} -> {answer}");
        }
    }
}
