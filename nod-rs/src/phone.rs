use chrono::{DateTime, Utc};
#[cfg(not(test))]
use nod_link::endpoint as open;
#[cfg(test)]
use nod_link::local_endpoint as open;
use nod_link::{Endpoint, EndpointId, Host, HostConfig, PairedDevice, SecretKey};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

const TICK: Duration = Duration::from_secs(15);
#[cfg(not(test))]
const RELAY_PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct Invitation {
    pub name: String,
    pub until: DateTime<Utc>,
}

struct Running {
    host: Host,
    endpoint: Endpoint,
    runtime: Arc<tokio::runtime::Runtime>,
    _ticker: Sender<()>,
}

pub struct Phone {
    port: u16,
    token: String,
    devices: PathBuf,
    running: Mutex<Option<Running>>,
    invitation: Mutex<Option<Invitation>>,
    problem: Mutex<Option<String>>,
    records: Mutex<()>,
}

fn locked<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|error| error.into_inner())
}

impl Phone {
    pub fn new(port: u16, token: String, devices: PathBuf) -> Self {
        Self {
            port,
            token,
            devices,
            running: Mutex::new(None),
            invitation: Mutex::new(None),
            problem: Mutex::new(None),
            records: Mutex::new(()),
        }
    }

    pub fn is_on(&self) -> bool {
        locked(&self.running).is_some()
    }

    pub fn turn_on(&self, key: SecretKey, tick: impl Fn() + Send + 'static) -> Result<(), String> {
        let mut running = locked(&self.running);
        if running.is_some() {
            return Ok(());
        }
        let started = self.start(key, tick);
        *locked(&self.problem) = started.as_ref().err().cloned();
        *running = Some(started?);
        Ok(())
    }

    fn start(&self, key: SecretKey, tick: impl Fn() + Send + 'static) -> Result<Running, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("nod-phone")
            .enable_all()
            .build()
            .map_err(|error| format!("Could not start the phone connection: {error}"))?;
        let endpoint = runtime
            .block_on(open(key))
            .map_err(|error| error.to_string())?;
        let host = {
            let _inside = runtime.enter();
            Host::start(
                endpoint.clone(),
                HostConfig {
                    port: self.port,
                    token: self.token.clone(),
                    devices: self.devices.clone(),
                },
            )
            .map_err(|error| error.to_string())?
        };
        let (ticker, stopped) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            while stopped.recv_timeout(TICK) == Err(RecvTimeoutError::Timeout) {
                tick();
            }
        });
        Ok(Running {
            runtime: Arc::new(runtime),
            endpoint,
            host,
            _ticker: ticker,
        })
    }

    pub fn turn_off(&self) {
        let mut running = locked(&self.running);
        *locked(&self.invitation) = None;
        *locked(&self.problem) = None;
        if let Some(running) = running.take() {
            running.runtime.block_on(running.endpoint.close());
        }
    }

    pub fn invite(&self, name: String, lasts: Duration) -> Result<(String, Invitation), String> {
        const OFF: &str = "Turn on phone access first.";
        #[cfg(not(test))]
        {
            let (runtime, endpoint) = locked(&self.running)
                .as_ref()
                .map(|running| (Arc::clone(&running.runtime), running.endpoint.clone()))
                .ok_or(OFF)?;
            runtime
                .block_on(async { tokio::time::timeout(RELAY_PATIENCE, endpoint.online()).await })
                .map_err(|_| {
                    "Could not reach a relay server. Check this computer's internet connection and try again."
                })?;
        }
        let running = locked(&self.running);
        let code = running.as_ref().ok_or(OFF)?.host.invite(lasts);
        let invitation = Invitation {
            name,
            until: Utc::now() + lasts,
        };
        *locked(&self.invitation) = Some(invitation.clone());
        Ok((code.to_string(), invitation))
    }

    pub fn cancel_invite(&self) {
        let running = locked(&self.running);
        if let Some(running) = running.as_ref() {
            running.host.invite(Duration::ZERO);
        }
        *locked(&self.invitation) = None;
    }

    pub fn invitation(&self) -> Option<Invitation> {
        locked(&self.invitation)
            .clone()
            .filter(|invitation| invitation.until > Utc::now())
    }

    pub fn used_invitation(&self, paired_at: u64) -> Option<String> {
        let mut invitation = locked(&self.invitation);
        invitation
            .take_if(|current| {
                i64::try_from(paired_at).is_ok_and(|at| at <= current.until.timestamp())
            })
            .map(|used| used.name)
    }

    pub fn paired(&self) -> Result<Vec<PairedDevice>, String> {
        match locked(&self.running).as_ref() {
            Some(running) => Ok(running.host.devices()),
            None => Host::saved(&self.devices).map_err(|error| error.to_string()),
        }
    }

    pub fn routes(&self) -> Vec<(EndpointId, String)> {
        locked(&self.running)
            .as_ref()
            .map(|running| running.host.routes())
            .unwrap_or_default()
    }

    pub fn forget(&self, id: &EndpointId) -> Result<(), String> {
        match locked(&self.running).as_ref() {
            Some(running) => running.host.forget(id),
            None => Host::forget_saved(&self.devices, id),
        }
        .map_err(|error| error.to_string())
    }

    pub fn problem(&self) -> Option<String> {
        locked(&self.problem).clone()
    }

    pub fn set_problem(&self, problem: String) {
        *locked(&self.problem) = Some(problem);
    }

    pub fn records(&self) -> MutexGuard<'_, ()> {
        locked(&self.records)
    }

    #[cfg(test)]
    pub fn address(&self) -> Option<nod_link::EndpointAddr> {
        locked(&self.running)
            .as_ref()
            .map(|running| running.endpoint.addr())
    }
}
