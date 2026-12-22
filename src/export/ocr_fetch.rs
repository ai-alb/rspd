//! Gets the text files that are not on the PC yet (models and the 3 runtime dlls) into the models folder, on a
//! thread of its own, with the `curl.exe` and `tar.exe` that come with Windows (design.md s67). The models come from the
//! oar-ocr release, the dlls from Microsoft's `onnxruntime-directml` wheel on PyPI (a zip). A file is downloaded to a `.part` file, its size and SHA-256 are checked, then it is renamed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use super::ocr_engine::RUNTIME_FILES;

const MODELS_URL: &str = "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0/";
/// `onnxruntime-directml` 1.24.4.
const RUNTIME_URL: &str = "https://files.pythonhosted.org/packages/88/ea/33814eb0ec96775eda4c1d30b0d86e91d7d2cd0d84c66d3915aef0e06fa3/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl";
/// SHA-256 of that wheel (PyPI, checked 2026-12-22); change with the URL.
const RUNTIME_SHA256: &str = "f2ecb68b7b7b259d2ef3112ae760149f9b5a1e7c0fbb73d539da6250a648a614";
/// Where the dlls sit inside the wheel.
const RUNTIME_DIR: &str = "onnxruntime/capi";
/// `CREATE_NO_WINDOW`: no console window flashes up.
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

/// Where a file comes from and the least size it must have (a smaller one is a failed download).
fn min_size(name: &str) -> u64 {
    match name {
        "onnxruntime.dll" => 20_000_000,
        "DirectML.dll" => 18_000_000,
        "onnxruntime_providers_shared.dll" => 20_000,
        "ppocrv6_dict.txt" => 50_000,
        n if n.contains("small_det") => 9_000_000,
        n if n.contains("small_rec") => 20_000_000,
        n if n.contains("medium_det") => 60_000_000,
        n if n.contains("medium_rec") => 70_000_000,
        _ => 1,
    }
}

/// SHA-256 of the model files of release v0.7.0 (computed from the downloads 2026-12-22); change with `MODELS_URL`.
fn model_sha256(name: &str) -> Option<&'static str> {
    Some(match name {
        "ppocrv6_dict.txt" => "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
        "pp-ocrv6_small_det.onnx" => "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
        "pp-ocrv6_small_rec.onnx" => "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
        "pp-ocrv6_medium_det.onnx" => "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1",
        "pp-ocrv6_medium_rec.onnx" => "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba",
        _ => return None,
    })
}

/// What the thread is doing.
#[derive(Clone, Debug)]
pub enum State {
    /// Text for the person: the file being fetched.
    Running(String),
    Done,
    Failed(String),
}

/// A fetch in progress or finished.
pub struct Fetch(Arc<Mutex<State>>);

impl Fetch {
    /// Starts fetching `lacking` (file names, as `ocr::missing` gives them) into `dir`.
    pub fn start(dir: PathBuf, lacking: Vec<String>) -> Self {
        let state = Arc::new(Mutex::new(State::Running("Starting".to_owned())));
        let shared = Arc::clone(&state);
        let spawned = thread::Builder::new().name("text-fetch".to_owned()).spawn(move || {
            let end = match crate::guard::run(|| run(&dir, &lacking, &shared)) {
                Ok(Ok(())) => State::Done,
                Ok(Err(e)) => State::Failed(e),
                Err(p) => State::Failed(format!("The download failed ({p}).")),
            };
            set(&shared, end);
        });
        if let Err(e) = spawned {
            set(&state, State::Failed(format!("Could not start the download: {e}")));
        }
        Self(state)
    }

    pub fn state(&self) -> State {
        self.0.lock().map_or_else(|p| p.into_inner().clone(), |s| s.clone())
    }
}

fn set(state: &Mutex<State>, to: State) {
    match state.lock() {
        Ok(mut s) => *s = to,
        Err(p) => *p.into_inner() = to,
    }
}

fn run(dir: &Path, lacking: &[String], state: &Mutex<State>) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    let (dlls, models): (Vec<&String>, Vec<&String>) = lacking.iter().partition(|f| RUNTIME_FILES.contains(&f.as_str()));
    for name in models {
        set(state, State::Running(format!("Downloading {name}")));
        let want = model_sha256(name).ok_or_else(|| format!("No check value for {name}."))?;
        download(&format!("{MODELS_URL}{name}"), &dir.join(name), min_size(name), want)?;
    }
    if !dlls.is_empty() {
        set(state, State::Running("Downloading the OCR runtime".to_owned()));
        let zip = dir.join("text-runtime.whl");
        let tmp = dir.join("text-runtime.tmp");
        let _ = std::fs::remove_dir_all(&tmp);
        let done = runtime(dir, &zip, &tmp, &dlls);
        let _ = std::fs::remove_file(&zip);
        let _ = std::fs::remove_dir_all(&tmp);
        done?;
    }
    Ok(())
}

fn runtime(dir: &Path, zip: &Path, tmp: &Path, dlls: &[&String]) -> Result<(), String> {
    download(RUNTIME_URL, zip, 20_000_000, RUNTIME_SHA256)?;
    std::fs::create_dir_all(tmp).map_err(|e| format!("Could not make a temp folder: {e}"))?;
    let mut cmd = Command::new(system("tar.exe"));
    cmd.arg("-xf").arg(zip).arg("-C").arg(tmp);
    cmd.args(dlls.iter().map(|name| format!("{RUNTIME_DIR}/{name}")));
    quiet(&mut cmd);
    let out = cmd.output().map_err(|e| format!("Could not start tar.exe to open the runtime file: {e}"))?;
    if !out.status.success() {
        return Err("The runtime file could not be opened.".to_owned());
    }
    for name in dlls {
        let from = tmp.join(RUNTIME_DIR).join(name);
        let size = std::fs::metadata(&from).map_or(0, |m| m.len());
        if size < min_size(name) {
            return Err(format!("{name} is missing or too small in the runtime file."));
        }
        let to = dir.join(name);
        // copied to a `.part` file first: a stop half way must not leave a short dll under the real name
        let part = PathBuf::from(format!("{}.part", to.display()));
        if let Err(e) = std::fs::copy(&from, &part).and_then(|_| std::fs::rename(&part, &to)) {
            let _ = std::fs::remove_file(&part);
            return Err(format!("Could not write {}: {e}", to.display()));
        }
    }
    Ok(())
}

/// The file is the expected one, by the `certutil.exe` that comes with Windows.
fn check_hash(file: &Path, want: &str) -> Result<(), String> {
    let mut cmd = Command::new(system("certutil.exe"));
    cmd.arg("-hashfile").arg(file).arg("SHA256");
    quiet(&mut cmd);
    cmd.stdout(Stdio::piped());
    let out = cmd.output().map_err(|e| format!("Could not start certutil.exe to check the download: {e}"))?;
    if out.status.success() && hash_in(&String::from_utf8_lossy(&out.stdout)).is_some_and(|got| got == want) {
        Ok(())
    } else {
        Err("A downloaded file failed its check and was not used. Try again.".to_owned())
    }
}

/// The hash in `certutil` output: the line of 64 hex digits (older Windows puts spaces between the bytes).
fn hash_in(text: &str) -> Option<String> {
    text.lines().map(|l| l.split_whitespace().collect::<String>()).find(|l| l.len() == 64 && l.bytes().all(|b| b.is_ascii_hexdigit())).map(|l| l.to_ascii_lowercase())
}

/// A tool that comes with Windows, by its full path: by bare name Windows looks next to the exe first (R99).
fn system(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    Path::new(&root).join("System32").join(name)
}

fn quiet(cmd: &mut Command) {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// `url` to `to`, through a `.part` file; fails when the size is under `min` or the SHA-256 is not `sha`.
fn download(url: &str, to: &Path, min: u64, sha: &str) -> Result<(), String> {
    let part = PathBuf::from(format!("{}.part", to.display()));
    let _ = std::fs::remove_file(&part);
    let mut cmd = Command::new(system("curl.exe"));
    cmd.args(["-sS", "-L", "--fail", "--max-time", "3600", "-o"]).arg(&part).arg(url);
    quiet(&mut cmd);
    let out = cmd.output().map_err(|e| format!("Could not start curl.exe: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part);
        let said = String::from_utf8_lossy(&out.stderr);
        let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no message");
        return Err(format!("The download of {url} failed: {last}"));
    }
    if std::fs::metadata(&part).map_or(0, |m| m.len()) < min {
        let _ = std::fs::remove_file(&part);
        return Err(format!("The download of {url} is too small."));
    }
    if let Err(e) = check_hash(&part, sha) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, to).map_err(|e| format!("Could not write {}: {e}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_from_certutil() {
        let h = "ab".repeat(32);
        assert_eq!(hash_in(&format!("SHA256 hash of x:\r\n{h}\r\nCertUtil: done.")), Some(h.clone()));
        assert_eq!(hash_in(&"AB ".repeat(32)), Some(h));
        assert_eq!(hash_in("CertUtil: failed"), None);
    }

    #[test]
    fn every_text_file_has_a_size_floor() {
        for f in ["pp-ocrv6_small_det.onnx", "pp-ocrv6_medium_rec.onnx", "onnxruntime.dll", "DirectML.dll", "ppocrv6_dict.txt"] {
            assert!(min_size(f) > 1, "{f}");
        }
        assert!(min_size("pp-ocrv6_medium_det.onnx") > min_size("pp-ocrv6_small_det.onnx"));
        for f in ["ppocrv6_dict.txt", "pp-ocrv6_small_det.onnx", "pp-ocrv6_medium_rec.onnx"] {
            assert!(model_sha256(f).is_some_and(|h| h.len() == 64), "{f}");
        }
    }
}
