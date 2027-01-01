//! One shell and what it says.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use alacritty_terminal::{
    event::{Event as TermEvent, EventListener, WindowSize},
    event_loop::{EventLoop as PtyLoop, EventLoopSender, Msg},
    sync::FairMutex,
    term::{Config, Term},
    tty,
    vte::ansi::CursorStyle,
};
use smithay_client_toolkit::reexports::calloop::channel;

use crate::GridSize;

/// Forwards what a shell's own thread says into the main loop, with which part it is.
#[derive(Clone)]
pub struct Proxy(u64, channel::Sender<(u64, TermEvent)>);

impl EventListener for Proxy {
    fn send_event(&self, event: TermEvent) {
        let _ = self.1.send((self.0, event));
    }
}

pub struct Part {
    pub term: Arc<FairMutex<Term<Proxy>>>,
    pty: EventLoopSender,
    shell: u32,
    size: GridSize,
    /// It was opened for this PC, so that's its name.
    called: Option<String>,
}

/// What a part begins with.
#[derive(Default)]
pub struct Begin {
    pub folder: Option<PathBuf>,
    /// A program and its words; the person's own shell without.
    pub run: Option<Vec<String>>,
    pub called: Option<String>,
}

fn config(cursor: CursorStyle) -> Config { Config { default_cursor_style: cursor, ..Config::default() } }

fn window_size(size: GridSize, cell: (f32, f32)) -> WindowSize {
    WindowSize { num_lines: size.lines as u16, num_cols: size.cols as u16, cell_width: cell.0 as u16, cell_height: cell.1 as u16 }
}

impl Part {
    pub fn start(id: u64, tx: channel::Sender<(u64, TermEvent)>, begin: Begin, cursor: CursorStyle, size: GridSize, cell: (f32, f32)) -> std::io::Result<Part> {
        let proxy = Proxy(id, tx);
        let term = Arc::new(FairMutex::new(Term::new(config(cursor), &size, proxy.clone())));
        let mut env = HashMap::new();
        for (k, v) in [("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("TERM_PROGRAM", "brackhorn-terminal")] { env.insert(k.to_string(), v.to_string()); }
        let working_directory = begin.folder.filter(|f| f.is_dir()).or_else(|| std::env::var_os("HOME").map(Into::into));
        let shell = begin.run.and_then(|mut words| (!words.is_empty()).then(|| tty::Shell::new(words.remove(0), words)));
        let options = tty::Options { shell, working_directory, drain_on_exit: false, env };
        let pty = tty::new(&options, window_size(size, cell), 0)?;
        let shell = pty.child().id();
        let pty_loop = PtyLoop::new(term.clone(), proxy, pty, false, false)?;
        let pty = pty_loop.channel();
        pty_loop.spawn();
        Ok(Part { term, pty, shell, size, called: begin.called })
    }

    pub fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() { let _ = self.pty.send(Msg::Input(bytes.into())); }
    }

    pub fn resize(&mut self, size: GridSize, cell: (f32, f32)) {
        if size == self.size { return; }
        self.size = size;
        self.term.lock().resize(size);
        let _ = self.pty.send(Msg::Resize(window_size(size, cell)));
    }

    pub fn set_cursor(&self, cursor: CursorStyle) { self.term.lock().set_options(config(cursor)); }

    /// The folder it's in now.
    pub fn folder(&self) -> Option<PathBuf> { std::fs::read_link(format!("/proc/{}/cwd", self.shell)).ok() }

    /// What to call it: the PC it's signed in to over ssh, or the folder it's in.
    pub fn name(&self) -> String {
        if let Some(called) = &self.called { return called.clone(); }
        let running = std::fs::read_to_string(format!("/proc/{}/stat", self.shell)).ok().and_then(|s| in_front(&s));
        let other = running.filter(|p| *p != self.shell).and_then(|p| std::fs::read(format!("/proc/{p}/cmdline")).ok()).and_then(|c| ssh_to(&c));
        other.unwrap_or_else(|| folder_name(self.folder(), std::env::var_os("HOME").map(PathBuf::from)))
    }
}

impl Drop for Part {
    fn drop(&mut self) { let _ = self.pty.send(Msg::Shutdown); }
}

fn folder_name(folder: Option<PathBuf>, home: Option<PathBuf>) -> String {
    match folder {
        Some(f) if home.as_ref() == Some(&f) => "Home".into(),
        Some(f) => f.file_name().map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned()),
        None => "Terminal".into(),
    }
}

/// The program that has the terminal now, from the shell's line in /proc.
fn in_front(stat: &str) -> Option<u32> { stat.rsplit_once(')')?.1.split_whitespace().nth(5)?.parse().ok() }

/// The PC an ssh command goes to.
fn ssh_to(command: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(command).into_owned();
    let mut words = text.split('\0').filter(|w| !w.is_empty());
    if words.next()?.rsplit('/').next()? != "ssh" { return None; }
    while let Some(word) = words.next() {
        let Some(option) = word.strip_prefix('-') else {
            let to = word.strip_prefix("ssh://").unwrap_or(word);
            return Some(to.rsplit('@').next().unwrap_or(to).to_string());
        };
        // (these say something more in the next word)
        if option.len() == 1 && "BbcDEeFIiJLlmOoPpQRSWw".contains(option) { words.next(); }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_tab_is_called() {
        let home = Some(PathBuf::from("/home/robin"));
        assert_eq!(folder_name(home.clone(), home.clone()), "Home");
        assert_eq!(folder_name(Some("/home/robin/games".into()), home.clone()), "games");
        assert_eq!(folder_name(Some("/".into()), home), "/");
        assert_eq!(ssh_to(b"/usr/bin/ssh\0-p\x0022\0-v\0robin@home-server\0ls\0").as_deref(), Some("home-server"));
        assert_eq!(ssh_to(b"vim\0ssh\0"), None);
        assert_eq!(in_front("812 (my (odd) sh) S 800 812 812 34816 950 4194304 1"), Some(950));
    }
}
