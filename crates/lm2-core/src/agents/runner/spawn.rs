//! 派一个子代理（[`Spawn`]）：备好子会话、记进父会话的任务表、起它的线程（从 `runner.rs` 原样挪过来）。

use crate::mpsc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

#[cfg(target_os = "android")]
use super::control;
use super::{Handle, Kin, Life, Spawner, Thread, locked, run};
use crate::agents::{Duty, NotSpawned, Order, Prepared, Spawn, Spawned, Upstream, prepare};
use crate::jobs::AgentLink;

impl Spawn for Spawner {
    fn spawn(&self, order: &Order<'_>, call: &str) -> Result<Spawned, NotSpawned> {
        let prepared = prepare(&self.parent, order, call)?;
        let session_id = prepared.session.meta.id.clone();
        let job = prepared.job.clone();
        let (tx, rx) = mpsc::channel();
        let handle = Handle {
            tx: Arc::new(Mutex::new(tx)),
            cancel: Arc::default(),
            stopped: Arc::new(AtomicBool::new(false)),
            thread: Arc::default(),
            told: Arc::default(),
            pulse: Arc::default(),
            #[cfg(target_os = "android")]
            heard: Arc::default(),
            life: Arc::new(Mutex::new(Life::Awake(Arc::clone(prepared.session.log())))),
            timer: Arc::default(),
            kin: Arc::new(Kin {
                paths: self.parent.paths.clone(),
                model: prepared.model.clone(),
                upstream: Upstream {
                    jobs: Arc::clone(&self.parent.jobs),
                    job: job.clone(),
                },
                steps: prepared.steps,
                cwd: prepared.cwd.clone(),
                id: session_id.clone(),
                parent: self.parent.session.clone(),
                #[cfg(target_os = "android")]
                watch: self.watch.clone(),
            }),
        };
        let (stopper, teller, looker) = (handle.clone(), handle.clone(), handle.clone());
        #[cfg(target_os = "android")]
        let stopper = control::held(&session_id, stopper);
        self.parent.jobs.add_agent(
            &job,
            order.description,
            call,
            AgentLink {
                session: session_id.clone(),
                log: Box::new(move || looker.log()),
                stop: Box::new(move || stopper.stop()),
                tell: Box::new(move |text| teller.tell(text)),
                pulse: Arc::clone(&handle.pulse),
            },
        );
        let Prepared {
            session,
            conn,
            first,
            text,
            ..
        } = prepared;
        handle.pulse.told(first);
        let runner = handle.clone();
        let thread = Thread::spawn(move || {
            run(
                runner,
                (session, conn),
                (Some(first), Duty::default(), text),
                &rx,
            );
        })
        .map_err(|_| NotSpawned::Failed)?;
        *locked(&handle.thread) = Some(thread);
        Ok(Spawned {
            job,
            session: session_id,
        })
    }

    fn forked(&self) -> bool {
        self.parent.forked
    }
}
