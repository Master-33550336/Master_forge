#![forbid(unsafe_code)]
fn main() -> Result<(), mf_wire::StreamError> {
    mf_worker::stdio(&mut mf_import::OnnxWorker::default())
}
