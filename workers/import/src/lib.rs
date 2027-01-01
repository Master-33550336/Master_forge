#![forbid(unsafe_code)]
//! Import worker.
mod onnx;
pub use onnx::OnnxWorker;

#[cfg(test)]
mod tests {
    use super::{OnnxWorker, onnx::staged};
    use mf_worker::Worker;

    #[test]
    fn one_artifact_per_worker_even_after_unload() {
        let mut worker = OnnxWorker::default();
        assert!(worker.load(b"first").is_ok());
        worker.unload();
        assert!(worker.load(b"second").is_err());
    }

    #[test]
    fn staged_paths_only_accept_object_ids() {
        assert!(staged(&"a".repeat(64)).is_ok());
        for bad in ["a", "../data", &"F".repeat(64), &"/".repeat(64)] {
            assert!(staged(bad).is_err());
        }
    }
}
