//! Terminal raw-mode and arrow-key list selector for `mundus menu`.

#[cfg(any(unix, test))]
use std::io::Read;
use std::io::{self, BufRead, IsTerminal, Write};
#[cfg(unix)]
use std::process::{Command, Output, Stdio};

#[cfg(any(unix, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Up,
    Down,
    Enter,
    Back,
    Quit,
    Char(char),
}

pub(crate) fn is_interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

#[cfg(any(unix, test))]
pub(crate) fn decode_key(reader: &mut impl Read) -> io::Result<Option<Key>> {
    let mut b = [0u8; 1];
    if reader.read(&mut b)? == 0 {
        return Ok(None);
    }
    Ok(Some(match b[0] {
        b'\r' | b'\n' => Key::Enter,
        0x03 | b'q' | b'Q' => Key::Quit,
        b'k' | b'K' => Key::Up,
        b'j' | b'J' => Key::Down,
        0x1b => {
            let (mut n, mut c) = ([0u8; 1], [0u8; 1]);
            let seq =
                reader.read(&mut n)? > 0 && matches!(n[0], b'[' | b'O') && reader.read(&mut c)? > 0;
            match (seq, c[0]) {
                (true, b'A') => Key::Up,
                (true, b'B') => Key::Down,
                _ => Key::Back,
            }
        }
        ch if ch.is_ascii() => Key::Char(char::from(ch)),
        _ => Key::Char('\0'),
    }))
}

pub(crate) fn select_item(hdr: &str, items: &[String], footer: &str) -> io::Result<Option<usize>> {
    if items.is_empty() {
        return Ok(None);
    }
    #[cfg(unix)]
    if is_interactive() {
        if let Ok(choice) = select_item_tty(hdr, items, footer) {
            return Ok(choice);
        }
    }
    select_item_fallback(hdr, items, footer)
}

pub(crate) fn wait_for_continue() -> io::Result<()> {
    let mut out = io::stdout();
    #[cfg(unix)]
    if is_interactive() {
        write!(out, "\n\x1b[2mPress any key to return...\x1b[0m").and_then(|()| out.flush())?;
        if let Ok(_guard) = RawModeGuard::enter() {
            let mut stdin = io::stdin().lock();
            while decode_key(&mut stdin)?.is_none() {}
            return writeln!(out);
        }
    }
    write!(out, "\nPress Enter to return...").and_then(|()| out.flush())?;
    let _ = io::stdin().lock().read_line(&mut String::new())?;
    Ok(())
}

#[cfg(unix)]
fn select_item_tty(hdr: &str, items: &[String], footer: &str) -> io::Result<Option<usize>> {
    let _guard = RawModeGuard::enter()?;
    let (mut stdin, mut out, mut sel) = (io::stdin().lock(), io::stdout(), 0usize);
    let _ = write!(out, "\x1b[?25l");
    loop {
        write!(out, "\x1b[2J\x1b[H{hdr}\n\n")?;
        for (i, item) in items.iter().enumerate() {
            if i == sel {
                writeln!(out, "  \x1b[1;36;7m ❯ {item} \x1b[0m")?;
            } else {
                writeln!(out, "    {item}")?;
            }
        }
        if !footer.is_empty() {
            writeln!(out, "\n\x1b[2m{footer}\x1b[0m")?;
        }
        out.flush()?;
        match loop {
            if let Some(k) = decode_key(&mut stdin)? {
                break k;
            }
        } {
            Key::Up => sel = sel.checked_sub(1).unwrap_or(items.len() - 1),
            Key::Down => sel = (sel + 1) % items.len(),
            Key::Enter => return Ok(Some(sel)),
            Key::Back | Key::Quit => return Ok(None),
            Key::Char(_) => {}
        }
    }
}

fn select_item_fallback(hdr: &str, items: &[String], footer: &str) -> io::Result<Option<usize>> {
    let mut out = io::stdout();
    writeln!(out, "\n{hdr}")?;
    for (i, item) in items.iter().enumerate() {
        writeln!(out, "  [{}] {item}", i + 1)?;
    }
    if !footer.is_empty() {
        writeln!(out, "{footer}")?;
    }
    write!(out, "Select number (blank/q to cancel): ").and_then(|()| out.flush())?;
    let mut line = String::new();
    let ok = io::stdin().lock().read_line(&mut line)? > 0;
    let idx = line
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|i| i.checked_sub(1));
    Ok(ok.then_some(idx).flatten().filter(|&i| i < items.len()))
}

#[cfg(unix)]
struct RawModeGuard(String);

#[cfg(unix)]
impl RawModeGuard {
    fn stty(args: &[&str]) -> io::Result<Output> {
        Command::new("stty")
            .args(args)
            .stdin(Stdio::inherit())
            .output()
    }

    fn enter() -> io::Result<Self> {
        let saved = Self::stty(&["-g"])?;
        let raw = Self::stty(&["-icanon", "-echo", "min", "0", "time", "1"])?;
        if !saved.status.success() || !raw.status.success() {
            return Err(io::Error::other("stty raw mode failed"));
        }
        Ok(Self(String::from_utf8_lossy(&saved.stdout).trim().into()))
    }
}

#[cfg(unix)]
impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = write!(io::stdout(), "\x1b[?25h").and_then(|()| io::stdout().flush());
        let _ = Self::stty(&[&self.0]);
    }
}
