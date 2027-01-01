use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};
use serde_json::Value;

use super::{AgentTerminal, Foreground, Multiplexer, Place, Scope};

pub struct Herdr {
    /// The address of paned's own terminal.
    own: String,
}

impl Herdr {
    pub fn from_env() -> Option<Self> {
        let own = std::env::var("HC_TERMINAL_ID").ok()?;
        Some(Self { own })
    }
}

fn hc(arguments: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("hc")
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .context("running herdr's hc")?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!("{}", error.lines().next().unwrap_or("herdr's hc failed"));
    }
    Ok(output.stdout)
}

fn get(address: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&hc(&["get", address, "--json"])?)?)
}

impl Multiplexer for Herdr {
    fn name(&self) -> &'static str {
        "herdr"
    }

    fn place(&self) -> Result<Place> {
        let terminal = get(&self.own)?;
        let label = |name: &str| terminal["labels"][name].as_str().map(str::to_string);
        Ok(Place {
            tab: label("herdr.tab"),
            space: label("herdr.space"),
        })
    }

    fn agents(&self, scope: Scope) -> Result<Vec<AgentTerminal>> {
        let label = match scope {
            Scope::Tab(tab) => Some(format!("herdr.tab={tab}")),
            Scope::Space(space) => Some(format!("herdr.space={space}")),
            Scope::Everywhere => None,
        };
        let mut arguments = vec!["ls", "--json"];
        if let Some(label) = &label {
            arguments.extend(["--label", label]);
        }
        let listed: Value = serde_json::from_slice(&hc(&arguments)?)?;
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let agents = listed["terminals"]
            .as_array()
            .into_iter()
            .flatten()
            // Only programs that report a status are agents.
            .filter(|terminal| {
                terminal["status"].is_string() && terminal["address"] != self.own.as_str()
            })
            .map(|terminal| AgentTerminal {
                address: text(&terminal["address"]),
                name: text(&terminal["agent"]),
                status: Some(text(&terminal["status"])),
                process: None,
                folder: text(&terminal["cwd"]).into(),
            });
        Ok(agents.collect())
    }

    fn foreground(&self, address: &str) -> Result<Foreground> {
        let terminal = get(address)?;
        Ok(Foreground {
            title: terminal["title"].as_str().map(str::to_string),
            pid: terminal["foreground"]["pid"].as_u64(),
        })
    }

    fn screen(&self, address: &str) -> Result<String> {
        Ok(String::from_utf8_lossy(&hc(&["read", address])?).into_owned())
    }

    fn checks_process(&self) -> bool {
        false
    }

    fn send(&self, address: &str, _: Option<u64>, text: &str) -> Result<()> {
        hc(&["send", address, text]).map(drop)
    }
}
