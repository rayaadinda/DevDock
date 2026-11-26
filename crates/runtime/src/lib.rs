//! Windows process supervision, Job Object cleanup, TCP port discovery, health probes, and telemetry for DevDock.

pub mod discovery;
pub mod file_tailer;
pub mod health;
pub mod job_object;
pub mod log_buffer;
pub mod ports;
pub mod process_manager;
pub mod telemetry;
pub mod url_extract;

pub use discovery::{discover_running_services, kill_process_by_pid};
pub use health::{ProbeOutcome, run_health_probe};
pub use job_object::{JobError, ProcessJob, is_pid_alive};
pub use log_buffer::LogHub;
pub use ports::{TcpListenerEntry, list_listening_tcp_ports};
pub use process_manager::{RuntimeError, RuntimeHandle};
pub use telemetry::{StreamProbeState, TelemetryCollector};
pub use url_extract::{
    ExtractedUrl, extract_url_from_line, parse_ngrok_tunnels_json, query_ngrok_api,
};
