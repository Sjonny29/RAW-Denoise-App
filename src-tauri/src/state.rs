use std::sync::{Arc, Mutex};

use crate::engine::pipeline::Engine;

#[derive(Clone, Default)]
pub struct AppState {
    pub engine: Arc<Mutex<Engine>>,
    /// File handed to the executable on the command line, if any.
    pub startup_path: Arc<Option<String>>,
}

impl AppState {
    pub fn new(startup_path: Option<String>) -> Self {
        Self {
            engine: Arc::new(Mutex::new(Engine::default())),
            startup_path: Arc::new(startup_path),
        }
    }
}
