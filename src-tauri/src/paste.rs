//! Put text into whatever app has focus: clipboard + a synthetic Ctrl+V.

use std::thread::sleep;
use std::time::Duration;

use anyhow::{anyhow, Result};
use enigo::{Direction, Enigo, Key, Keyboard, Settings};

pub fn copy(text: &str) -> Result<()> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text.to_owned()))
        .map_err(|e| anyhow!("clipboard: {e}"))
}

/// Paste `text` at the cursor. With `restore`, the previous clipboard text comes back after.
pub fn paste(text: &str, restore: bool) -> Result<()> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| anyhow!("clipboard: {e}"))?;
    let previous = if restore { clipboard.get_text().ok() } else { None };

    clipboard.set_text(text.to_owned()).map_err(|e| anyhow!("clipboard: {e}"))?;
    // Give clipboard listeners (and the target app) a beat to see the new content.
    sleep(Duration::from_millis(60));

    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| anyhow!("keyboard: {e}"))?;
    // Virtual-key V, not the character 'v': the same physical paste on AZERTY and QWERTY.
    #[cfg(target_os = "windows")]
    let v = Key::Other(0x56);
    #[cfg(not(target_os = "windows"))]
    let v = Key::Unicode('v');

    // If the hotkey's own modifiers are still down, Ctrl+V would arrive as Ctrl+Alt+V.
    for held in [Key::Alt, Key::Shift, Key::Meta] {
        let _ = enigo.key(held, Direction::Release);
    }
    enigo.key(Key::Control, Direction::Press).map_err(|e| anyhow!("keyboard: {e}"))?;
    let click = enigo.key(v, Direction::Click);
    let _ = enigo.key(Key::Control, Direction::Release);
    click.map_err(|e| anyhow!("keyboard: {e}"))?;

    if let Some(previous) = previous {
        // The target app reads the clipboard asynchronously; restoring too early pastes the old text.
        sleep(Duration::from_millis(350));
        let _ = clipboard.set_text(previous);
    }
    Ok(())
}
