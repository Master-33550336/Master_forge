//! One pinned Python process. Only the staged object IDs select files.
use mf_types::{ObjectId, ObjectType};
use mf_wire::{MAX_BYTES, MAX_DEPTH, MAX_TEXT};
use mf_worker::{Answer, Call, Worker};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

#[derive(Default)]
pub struct OnnxWorker {
    loaded: Option<ObjectId>,
    used: bool,
}

impl Worker for OnnxWorker {
    const ARTIFACT: ObjectType = ObjectType::BLOB;

    fn load(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        if self.used || bytes.len() > MAX_BYTES {
            return Err("Use a fresh worker and a graph within the byte budget.".into());
        }
        self.used = true;
        self.loaded = Some(Self::ARTIFACT.id_of(bytes));
        Ok(vec![])
    }

    fn unload(&mut self) {
        self.loaded = None;
    }

    fn run(&mut self, call: &Call, repeat: u32) -> Result<Answer, String> {
        let source = self
            .loaded
            .take()
            .ok_or("Load one graph in a fresh worker.")?;
        if repeat != 0 || call.repeats() != 1 {
            return Err("Request exactly one extraction per worker.".into());
        }
        extract(source)
            .map_err(|_| "Check the pinned interpreter, staged inputs and worker limits.".into())
    }
}

pub(super) fn staged(id: &str) -> io::Result<&str> {
    if id.len() != 64
        || !id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(id)
}

fn read(name: &str, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    fs::File::open(name)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

fn extract(source: ObjectId) -> io::Result<Answer> {
    let setting = |name| env::var(name).map_err(io::Error::other);
    let python = setting("MF_EXE")?;
    let desired = setting("MF_TOOLS")?;
    if !Path::new(&python).is_absolute()
        || ObjectType::BLOB.id_of(&fs::read(&python)?).to_hex() != setting("MF_PIN")?
        || source.to_hex() != setting("MF_QUERY")?
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    for (name, bytes) in [
        ("importer.py", include_bytes!("../importer.py").as_slice()),
        ("onnx_data.py", include_bytes!("../onnx_data.py").as_slice()),
        ("onnx_shim.py", include_bytes!("../onnx_shim.py").as_slice()),
    ] {
        fs::File::create_new(name)?.write_all(bytes)?;
    }
    let mut command = Command::new(python);
    command
        .env_clear()
        .args(["-I", "-B", "onnx_shim.py"])
        .arg(source.to_hex())
        .arg(MAX_BYTES.to_string())
        .arg(MAX_DEPTH.to_string());
    if env::var_os("MF_EXTERNAL").is_some() {
        command
            .arg(setting("MF_LOCATION")?)
            .arg(staged(&setting("MF_EXTERNAL")?)?);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| {
        let mut output = BufReader::new(child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?);
        let mut tools = vec![];
        output
            .by_ref()
            .take(MAX_BYTES as u64)
            .read_until(b'\n', &mut tools)?;
        if tools.pop() != Some(b'\n') || tools.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let actual = ObjectType::BLOB.id_of(&tools);
        let matches = actual.to_hex() == desired;
        child
            .stdin
            .take()
            .ok_or(io::ErrorKind::BrokenPipe)?
            .write_all(if matches { b"go\n" } else { b"deny\n" })?;
        let mut outcome = String::new();
        output.take(MAX_TEXT as u64).read_to_string(&mut outcome)?;
        // The full machine-local tool record never enters the reply.
        let mut blobs = vec![("toolchain".into(), actual.as_bytes().to_vec())];
        match outcome.as_str() {
            "Denied\n" => blobs.push((
                "denied".into(),
                b"Use the pinned worker environment.".to_vec(),
            )),
            "Unreadable\n" if matches => {
                blobs.push(("unreadable".into(), read("reason", MAX_TEXT)?))
            }
            "Captured\n" if matches => {
                blobs.push(("graph".into(), read("graph", MAX_BYTES)?));
                let name = if Path::new("unresolved").try_exists()? {
                    "unresolved"
                } else {
                    "evidence"
                };
                blobs.push((name.into(), read(name, MAX_BYTES)?));
            }
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        Ok(Answer {
            blobs,
            ..Answer::default()
        })
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    if !child.wait()?.success() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    result
}
