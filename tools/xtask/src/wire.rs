//! Explicit regeneration only. Neither CI nor a consumer build runs protoc.
use std::{fs, io, path::Path, process::Command};
pub fn run(root: &Path, write: bool) -> io::Result<()> {
    let tool = std::env::var_os("PROTOC").unwrap_or_else(|| "protoc".into());
    let version = match Command::new(&tool).arg("--version").output() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(io::Error::other("wire not checked: protoc is absent"));
        }
        result => result?,
    };
    if !version.status.success() || version.stdout != b"libprotoc 29.3\n" {
        return Err(io::Error::other("wire not checked: use libprotoc 29.3"));
    }
    let src = root.join("crates/mf-wire");
    let temp = root
        .join("target")
        .join(format!("wire-{}", std::process::id()));
    fs::create_dir_all(&temp)?;
    let result = (|| {
        prost_build::Config::new()
            .protoc_executable(&tool)
            .out_dir(&temp)
            .file_descriptor_set_path(temp.join("schema.bin"))
            .skip_source_info()
            .compile_protos(&[src.join("contract.proto")], &[&src])?;
        // Generate the service separately. The message descriptor and source
        // remain solely a function of contract.proto.
        let service = tonic_prost_build::configure()
            .build_transport(false)
            .codec_path("crate::service::FrameCodec")
            .service_generator();
        prost_build::Config::new()
            .protoc_executable(tool)
            .out_dir(&temp)
            .extern_path(".forge.v1", "crate")
            .service_generator(Box::new(Control(service)))
            .compile_protos(&[src.join("service.proto")], &[&src])?;
        for name in ["forge.v1.rs", "schema.bin", "forge.service.v1.rs"] {
            let file = src.join("generated").join(name);
            let generated = fs::read(temp.join(name))?;
            if write {
                fs::write(file, generated)?;
            } else if fs::read(file)? != generated {
                return Err(io::Error::other(format!(
                    "{name} differs from the schema, review and regenerate it"
                )));
            }
        }
        Ok(())
    })();
    fs::remove_dir_all(temp)?;
    result
}

// Generate the descriptor and the Tonic implementation from the same methods.
// A new command also requires a policy in the wire crate (exhaustive match).
struct Control(Box<dyn prost_build::ServiceGenerator>);

impl prost_build::ServiceGenerator for Control {
    fn generate(&mut self, service: prost_build::Service, buf: &mut String) {
        use std::fmt::Write;
        buf.push_str("#[derive(Clone,Copy,Debug,PartialEq,Eq)] pub enum Method {");
        for method in &service.methods {
            write!(buf, "{},", method.proto_name).unwrap();
        }
        buf.push_str("} pub const COMMANDS: &[Descriptor] = &[");
        for method in &service.methods {
            let rpc = &method.proto_name;
            let verb = method.name.replace('_', "-");
            let streaming = method.server_streaming;
            write!(buf, "Descriptor {{ method: Method::{rpc}, verb: {verb:?}, rpc: {rpc:?}, streaming: {streaming} }},").unwrap();
        }
        buf.push_str("];");
        self.0.generate(service, buf);
    }

    fn finalize(&mut self, buf: &mut String) {
        self.0.finalize(buf);
    }

    fn finalize_package(&mut self, package: &str, buf: &mut String) {
        self.0.finalize_package(package, buf);
    }
}
