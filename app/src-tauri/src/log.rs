use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const ROTATED_FILES: usize = 3;
static LOCK: Mutex<()> = Mutex::new(());

pub fn folder() -> PathBuf {
    crate::library::Library::default_root().with_file_name("logs")
}

pub fn open_folder() -> io::Result<()> {
    let dir = folder();
    fs::create_dir_all(&dir)?;

    #[cfg(target_os = "windows")]
    {
        Command::new("explorer").arg(dir).spawn().map(|_| ())
    }

    #[cfg(not(target_os = "windows"))]
    {
        #[cfg(target_os = "macos")]
        let program = "open";
        #[cfg(not(target_os = "macos"))]
        let program = "xdg-open";

        let status = Command::new(program).arg(dir).status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("{program} exited with {status}")))
        }
    }
}

pub fn warn(message: &str) {
    let _guard = crate::lock(&LOCK);
    let _ = append(&folder(), message, MAX_BYTES);
}

fn append(dir: &Path, message: &str, max_bytes: u64) -> io::Result<()> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let line = format!(
        "{}.{:03} WARN {message}\n",
        timestamp.as_secs(),
        timestamp.subsec_millis()
    );
    fs::create_dir_all(dir)?;
    let path = dir.join("app.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() + line.len() as u64 > max_bytes) {
        for index in (1..=ROTATED_FILES).rev() {
            let source = if index == 1 {
                path.clone()
            } else {
                dir.join(format!("app.log.{}", index - 1))
            };
            match fs::rename(source, dir.join(format!("app.log.{index}"))) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_keeps_the_current_log_and_three_previous_logs() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..6 {
            append(dir.path(), &format!("event {n}"), 45).unwrap();
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
        for (n, file) in ["app.log", "app.log.1", "app.log.2", "app.log.3"]
            .into_iter()
            .enumerate()
        {
            let line = fs::read_to_string(dir.path().join(file)).unwrap();
            let (timestamp, message) = line.trim_end().split_once(" WARN ").unwrap();
            assert!(timestamp.parse::<f64>().unwrap() > 0.0);
            assert_eq!(message, format!("event {}", 5 - n));
        }
    }
}
