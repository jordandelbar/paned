//! What paned needs from the program that its terminal runs in, to find the agents next to it.
//! Another one needs an implementation of [`Multiplexer`], a line in [`current`] and its
//! variables in [`VARIABLES`].

mod herdr;
mod tmux;

use std::path::PathBuf;

use anyhow::Result;

/// What a multiplexer sets in its terminals. An agent that paned starts itself must not see these,
/// or its hooks would report that paned's own terminal runs an agent.
pub const VARIABLES: &[&str] = &["HC_TERMINAL_ID", "HERDR_ENV", "TMUX", "TMUX_PANE"];

/// Where paned's own terminal is. Paned compares these between its instances, so they have to be
/// unique, also among other multiplexers and other servers of the same one.
#[derive(Default)]
pub struct Place {
    pub tab: Option<String>,
    /// What holds the tabs of one project, such as a session.
    pub space: Option<String>,
}

pub enum Scope<'a> {
    Tab(&'a str),
    Space(&'a str),
    Everywhere,
}

/// A terminal that runs an agent.
pub struct AgentTerminal {
    pub address: String,
    /// Of the program, such as `claude` or `codex`.
    pub name: String,
    /// None if the multiplexer cannot tell.
    pub status: Option<String>,
    /// To tell it from a later agent in the same terminal. None if the multiplexer does not need it.
    pub process: Option<u64>,
    pub folder: PathBuf,
}

pub struct Foreground {
    pub title: Option<String>,
    pub pid: Option<u64>,
}

/// These all may block, so they are not for the main thread.
pub trait Multiplexer: Send + Sync {
    /// For messages.
    fn name(&self) -> &'static str;

    fn place(&self) -> Result<Place>;

    /// Without paned's own terminal, and without the ones that run something else.
    fn agents(&self, scope: Scope) -> Result<Vec<AgentTerminal>>;

    /// What a terminal shows now.
    fn foreground(&self, address: &str) -> Result<Foreground>;

    /// The text that is on its screen now.
    fn screen(&self, address: &str) -> Result<String>;

    /// Whether `send` can tell when another agent is there now.
    fn checks_process(&self) -> bool;

    /// Types the text in an agent's prompt and submits it. Fails if the agent is asking something, as
    /// this would answer it, or if `process` is not the agent there any more. Waits while somebody else is typing there, if it can tell.
    fn send(&self, address: &str, process: Option<u64>, text: &str) -> Result<()>;
}

/// The one that paned runs in. With tmux in a herdr terminal both are there, and tmux is the inner
/// one.
pub fn current() -> Option<Box<dyn Multiplexer>> {
    if let Some(tmux) = tmux::Tmux::from_env() {
        return Some(Box::new(tmux));
    }
    Some(Box::new(herdr::Herdr::from_env()?))
}
