//! Source/task worker lifecycle model (cleanroom-spec 12: task processes, shared-memory
//! queues, crash restart and dead-man heartbeat handling).
//!
//! All timing is explicit (`now_ms`); no clocks are read here.  The model is pure state:
//! spawning real processes or shared-memory queues is outside this module.
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Stopped,
    Starting,
    Running,
    Crashed,
}

impl TaskState {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Stopped => "Stopped",
            TaskState::Starting => "Starting",
            TaskState::Running => "Running",
            TaskState::Crashed => "Crashed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskSpec {
    pub name: String,
    /// Shared-memory queue name (e.g. `::start_queue`, `::delete_memory`).
    pub queue: String,
    /// Maximum number of automatic restart attempts after a crash.
    pub max_restarts: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskWorker {
    pub spec: TaskSpec,
    pub state: TaskState,
    pub restarts: u32,
    pub last_heartbeat_ms: Option<u64>,
    pub pid: Option<u32>,
}

impl TaskWorker {
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.spec.name,
            "queue": self.spec.queue,
            "state": self.state.as_str(),
            "restarts": self.restarts,
            "maxRestarts": self.spec.max_restarts,
            "lastHeartbeatMs": self.last_heartbeat_ms,
            "pid": self.pid,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskManager {
    pub workers: Vec<TaskWorker>,
    pub heartbeat_timeout_ms: u64,
}

impl TaskManager {
    pub fn new(heartbeat_timeout_ms: u64) -> Self {
        Self { workers: Vec::new(), heartbeat_timeout_ms }
    }

    pub fn add_task(&mut self, spec: TaskSpec) -> bool {
        if spec.name.is_empty() || self.workers.iter().any(|w| w.spec.name == spec.name) {
            return false;
        }
        self.workers.push(TaskWorker {
            spec,
            state: TaskState::Stopped,
            restarts: 0,
            last_heartbeat_ms: None,
            pid: None,
        });
        true
    }

    pub fn worker(&self, name: &str) -> Option<&TaskWorker> {
        self.workers.iter().find(|w| w.spec.name == name)
    }

    fn worker_mut(&mut self, name: &str) -> Result<&mut TaskWorker, String> {
        self.workers
            .iter_mut()
            .find(|w| w.spec.name == name)
            .ok_or_else(|| format!("unknown task '{name}'"))
    }

    /// Start a stopped/crashed task with a process id at `now_ms`.
    pub fn start(&mut self, name: &str, pid: u32, now_ms: u64) -> Result<(), String> {
        let w = self.worker_mut(name)?;
        match w.state {
            TaskState::Stopped | TaskState::Crashed => {
                w.state = TaskState::Running;
                w.pid = Some(pid);
                w.last_heartbeat_ms = Some(now_ms);
                Ok(())
            }
            other => Err(format!("task '{name}' is {}", other.as_str())),
        }
    }

    /// Transition to `Starting` before the worker reports ready.
    pub fn mark_starting(&mut self, name: &str, now_ms: u64) -> Result<(), String> {
        let w = self.worker_mut(name)?;
        if w.state != TaskState::Stopped && w.state != TaskState::Crashed {
            return Err(format!("task '{name}' is {}", w.state.as_str()));
        }
        w.state = TaskState::Starting;
        w.last_heartbeat_ms = Some(now_ms);
        Ok(())
    }

    pub fn heartbeat(&mut self, name: &str, now_ms: u64) -> Result<(), String> {
        let w = self.worker_mut(name)?;
        if w.state != TaskState::Running && w.state != TaskState::Starting {
            return Err(format!("task '{name}' is {}", w.state.as_str()));
        }
        w.last_heartbeat_ms = Some(now_ms);
        Ok(())
    }

    pub fn stop(&mut self, name: &str) -> Result<(), String> {
        let w = self.worker_mut(name)?;
        w.state = TaskState::Stopped;
        w.pid = None;
        w.last_heartbeat_ms = None;
        Ok(())
    }

    /// Handle a task crash: auto-restart while `restarts < max_restarts`.
    /// Returns `true` when the task was restarted, `false` when it is permanently `Crashed`.
    pub fn on_crash(&mut self, name: &str, now_ms: u64) -> Result<bool, String> {
        let w = self.worker_mut(name)?;
        if w.restarts < w.spec.max_restarts {
            w.restarts += 1;
            w.state = TaskState::Running;
            w.pid = None;
            w.last_heartbeat_ms = Some(now_ms);
            Ok(true)
        } else {
            w.state = TaskState::Crashed;
            w.pid = None;
            w.last_heartbeat_ms = None;
            Ok(false)
        }
    }

    /// Detect running tasks whose last heartbeat is older than the timeout and apply the
    /// crash/restart policy.  Returns the names of affected tasks.
    pub fn check_timeouts(&mut self, now_ms: u64) -> Vec<String> {
        let timeout = self.heartbeat_timeout_ms;
        let stale: Vec<String> = self
            .workers
            .iter()
            .filter(|w| {
                w.state == TaskState::Running
                    && w.last_heartbeat_ms
                        .map(|hb| now_ms.saturating_sub(hb) > timeout)
                        .unwrap_or(true)
            })
            .map(|w| w.spec.name.clone())
            .collect();
        for name in &stale {
            let _ = self.on_crash(name, now_ms);
        }
        stale
    }

    pub fn running_count(&self) -> usize {
        self.workers
            .iter()
            .filter(|w| w.state == TaskState::Running || w.state == TaskState::Starting)
            .count()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "heartbeatTimeoutMs": self.heartbeat_timeout_ms,
            "running": self.running_count(),
            "workers": self.workers.iter().map(TaskWorker::to_json).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(name: &str, max_restarts: u32) -> TaskSpec {
        TaskSpec { name: name.into(), queue: format!("::{name}_queue"), max_restarts }
    }

    #[test]
    fn add_start_heartbeat_stop() {
        let mut m = TaskManager::new(5_000);
        assert!(m.add_task(spec("TaskSRTSource", 2)));
        assert!(!m.add_task(spec("TaskSRTSource", 2)), "duplicate name rejected");
        assert!(!m.add_task(spec("", 2)));
        assert_eq!(m.worker("TaskSRTSource").unwrap().state, TaskState::Stopped);
        m.mark_starting("TaskSRTSource", 100).unwrap();
        assert_eq!(m.worker("TaskSRTSource").unwrap().state, TaskState::Starting);
        assert!(m.start("TaskSRTSource", 42, 200).is_err(), "already starting");
        m.stop("TaskSRTSource").unwrap();
        m.start("TaskSRTSource", 42, 300).unwrap();
        assert_eq!(m.running_count(), 1);
        m.heartbeat("TaskSRTSource", 1_000).unwrap();
        assert_eq!(m.worker("TaskSRTSource").unwrap().last_heartbeat_ms, Some(1_000));
        m.stop("TaskSRTSource").unwrap();
        assert_eq!(m.running_count(), 0);
        assert!(m.heartbeat("TaskSRTSource", 2_000).is_err());
    }

    #[test]
    fn crash_restarts_until_max_then_dead() {
        let mut m = TaskManager::new(5_000);
        m.add_task(spec("TaskNDISource", 2));
        m.start("TaskNDISource", 10, 0).unwrap();
        assert_eq!(m.on_crash("TaskNDISource", 100).unwrap(), true);
        assert_eq!(m.worker("TaskNDISource").unwrap().restarts, 1);
        assert_eq!(m.worker("TaskNDISource").unwrap().state, TaskState::Running);
        assert_eq!(m.on_crash("TaskNDISource", 200).unwrap(), true);
        assert_eq!(m.worker("TaskNDISource").unwrap().restarts, 2);
        assert_eq!(m.on_crash("TaskNDISource", 300).unwrap(), false);
        assert_eq!(m.worker("TaskNDISource").unwrap().state, TaskState::Crashed);
        assert_eq!(m.running_count(), 0);
        // a crashed task can be started again manually
        m.start("TaskNDISource", 99, 400).unwrap();
        assert_eq!(m.running_count(), 1);
    }

    #[test]
    fn timeout_detection_and_json() {
        let mut m = TaskManager::new(5_000);
        m.add_task(spec("TaskAudio", 1));
        m.add_task(spec("TaskVideo", 1));
        m.start("TaskAudio", 1, 0).unwrap();
        m.start("TaskVideo", 2, 0).unwrap();
        m.heartbeat("TaskVideo", 8_000).unwrap();
        let stale = m.check_timeouts(10_000);
        assert_eq!(stale, vec!["TaskAudio".to_string()]);
        // TaskAudio was auto-restarted (restart 1), heartbeat refreshed to now
        let a = m.worker("TaskAudio").unwrap();
        assert_eq!(a.state, TaskState::Running);
        assert_eq!(a.restarts, 1);
        assert_eq!(a.last_heartbeat_ms, Some(10_000));
        // no stale tasks right now
        assert!(m.check_timeouts(11_000).is_empty());
        let j = m.to_json();
        assert_eq!(j["running"], 2);
        assert_eq!(j["workers"].as_array().unwrap().len(), 2);
    }
}
