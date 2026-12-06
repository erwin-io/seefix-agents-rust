pub mod assistant;
pub mod clarification;
pub mod completion;
mod completion_policy;
pub mod http;
pub mod image_processing;
pub mod model_json;
pub mod monitor;
pub mod ollama;
pub mod procurement;
pub mod remote_image;
pub mod scoring;
pub mod work_orders;

pub mod draft;
pub mod inspection;
pub mod report_engine;
mod report_planning;
pub mod report_workers;

mod inference_scheduler;

mod safety_hint;
