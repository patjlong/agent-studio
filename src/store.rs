use anyhow::{Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct JobSpec {
    pub key: String,
    pub title: String,
    pub prompt: String,
    pub runtime: String,
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub spec: JobSpec,
    pub state: String,
    pub worker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lease: Option<String>,
    pub expires: Option<i64>,
    pub output: Option<String>,
    pub error: Option<String>,
    pub created: i64,
    pub updated: i64,
}

pub struct Store {
    pub db: Connection,
    pub auto_improve: bool,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
          CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY, key TEXT UNIQUE NOT NULL,
          spec TEXT NOT NULL, state TEXT NOT NULL, worker TEXT, lease TEXT, expires INTEGER,
          resource TEXT, output TEXT, error TEXT, created INTEGER, updated INTEGER);
          CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER,
          job TEXT, kind TEXT, detail TEXT);
          CREATE TABLE IF NOT EXISTS workers(id TEXT PRIMARY KEY, node TEXT, runtimes TEXT,
          resource TEXT, seen INTEGER);
          CREATE TABLE IF NOT EXISTS feedback(id TEXT PRIMARY KEY, source TEXT UNIQUE,
          text TEXT, state TEXT NOT NULL, created INTEGER);",
        )?;
        let store = Self {
            db,
            auto_improve: false,
        };
        store.studio_initialize()?;
        store.chat_initialize()?;
        Ok(store)
    }
    fn event(&self, id: &str, kind: &str, detail: &str, time: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO events(ts,job,kind,detail) VALUES(?1,?2,?3,?4)",
            params![time, id, kind, detail],
        )?;
        Ok(())
    }
    pub fn submit(&self, spec: JobSpec) -> Result<Job> {
        ensure!(
            !spec.key.trim().is_empty() && spec.key.len() <= 160,
            "key must contain 1-160 characters"
        );
        ensure!(
            !spec.title.trim().is_empty() && spec.title.len() <= 200,
            "title must contain 1-200 characters"
        );
        ensure!(
            !spec.prompt.trim().is_empty() && spec.prompt.len() <= 32000,
            "prompt must contain 1-32000 bytes"
        );
        ensure!(
            !spec.runtime.is_empty() && spec.runtime.len() <= 80,
            "invalid runtime"
        );
        let old: Option<String> = self
            .db
            .query_row("SELECT id FROM jobs WHERE key=?1", [&spec.key], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(id) = old {
            let job = self.get(&id)?;
            ensure!(
                job.spec == spec,
                "idempotency key already binds different content"
            );
            return Ok(job);
        }
        let id = Uuid::new_v4().to_string();
        let time = now();
        self.db.execute(
            "INSERT INTO jobs(id,key,spec,state,created,updated) VALUES(?1,?2,?3,'queued',?4,?4)",
            params![id, spec.key, serde_json::to_string(&spec)?, time],
        )?;
        self.event(&id, "queued", "Task accepted by the shared system", time)?;
        self.get(&id)
    }
    pub fn get(&self, id: &str) -> Result<Job> {
        Ok(self.db.query_row("SELECT id,spec,state,worker,lease,expires,output,error,created,updated FROM jobs WHERE id=?1", [id], Self::row)?)
    }
    fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
        let text: String = r.get(1)?;
        let spec = serde_json::from_str(&text).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
        })?;
        Ok(Job {
            id: r.get(0)?,
            spec,
            state: r.get(2)?,
            worker: r.get(3)?,
            lease: r.get(4)?,
            expires: r.get(5)?,
            output: r.get(6)?,
            error: r.get(7)?,
            created: r.get(8)?,
            updated: r.get(9)?,
        })
    }
    pub fn jobs(&self) -> Result<Vec<Job>> {
        let mut stmt = self.db.prepare("SELECT id,spec,state,worker,lease,expires,output,error,created,updated FROM jobs ORDER BY created DESC,rowid DESC LIMIT 200")?;
        Ok(stmt
            .query_map([], Self::row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn expire(&self, time: i64) -> Result<()> {
        let ids = {
            let mut s = self
                .db
                .prepare("SELECT id FROM jobs WHERE state='running' AND expires<=?1")?;
            s.query_map([time], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for id in ids {
            self.db.execute("UPDATE jobs SET state='needs_review',lease=NULL,error='Worker lease expired; inspect effects before resubmitting',updated=?2 WHERE id=?1 AND state='running'",params![id,time])?;
            self.event(
                &id,
                "needs_review",
                "Outcome uncertain; automatic replay withheld",
                time,
            )?;
            self.feedback(&format!("lease:{id}"),"A worker lost its lease. Diagnose connectivity or process failure; inspect task evidence before retrying.")?;
        }
        Ok(())
    }
    pub fn claim(
        &mut self,
        worker: &str,
        node: &str,
        runtimes: &[String],
        resource: &str,
        time: i64,
    ) -> Result<Option<Job>> {
        ensure!(
            !worker.is_empty()
                && worker.len() < 160
                && !resource.is_empty()
                && !runtimes.is_empty(),
            "invalid worker"
        );
        self.expire(time)?;
        self.db.execute("INSERT INTO workers(id,node,runtimes,resource,seen) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET node=excluded.node,runtimes=excluded.runtimes,resource=excluded.resource,seen=excluded.seen",params![worker,node,serde_json::to_string(runtimes)?,resource,time])?;
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let busy: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE state='running' AND (resource=?1 OR worker=?2))", params![resource,worker],|r|r.get(0))?;
        if busy {
            return Ok(None);
        }
        let candidates = {
            let mut s =
                tx.prepare("SELECT id,spec FROM jobs WHERE state='queued' ORDER BY created,rowid")?;
            s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let selected = candidates.into_iter().find_map(|(id, text)| {
            let spec: JobSpec = serde_json::from_str(&text).ok()?;
            (runtimes.contains(&spec.runtime) && spec.node.as_deref().is_none_or(|n| n == node))
                .then_some(id)
        });
        let Some(id) = selected else { return Ok(None) };
        let lease = Uuid::new_v4().to_string();
        tx.execute("UPDATE jobs SET state='running',worker=?2,lease=?3,expires=?4,resource=?5,updated=?6 WHERE id=?1 AND state='queued'",params![id,worker,lease,time+60,resource,time])?;
        tx.execute(
            "INSERT INTO events(ts,job,kind,detail) VALUES(?1,?2,'running',?3)",
            params![time, id, worker],
        )?;
        tx.commit()?;
        Ok(Some(self.get(&id)?))
    }
    pub fn heartbeat(&self, id: &str, lease: &str, time: i64) -> Result<bool> {
        let active=self.db.execute("UPDATE jobs SET expires=?3,updated=?4 WHERE id=?1 AND lease=?2 AND state='running' AND expires>?4",params![id,lease,time+60,time])?==1;
        if active {
            self.db.execute(
                "UPDATE workers SET seen=?2 WHERE id=(SELECT worker FROM jobs WHERE id=?1)",
                params![id, time],
            )?;
        }
        Ok(active)
    }
    pub fn finish(
        &self,
        id: &str,
        lease: &str,
        output: &str,
        error: Option<&str>,
        time: i64,
    ) -> Result<()> {
        ensure!(
            output.len() <= 262144 && error.is_none_or(|e| e.len() <= 16000),
            "result exceeds limit"
        );
        let state = if error.is_some() {
            "failed"
        } else {
            "completed"
        };
        let changed=self.db.execute("UPDATE jobs SET state=?3,output=?4,error=?5,lease=NULL,expires=NULL,updated=?6 WHERE id=?1 AND lease=?2 AND state='running' AND expires>?6",params![id,lease,state,output,error,time])?;
        ensure!(
            changed == 1,
            "stale, cancelled, or expired lease; completion rejected"
        );
        self.event(
            id,
            state,
            "Worker returned a result; task-specific acceptance still applies",
            time,
        )?;
        let completed_job = self.get(id)?;
        if let Some(feedback_id) = completed_job.spec.key.strip_prefix("improve:") {
            let result: Value = serde_json::from_str(output).unwrap_or_default();
            let candidate_state = result["state"].as_str().unwrap_or("failed");
            let state = if matches!(
                candidate_state,
                "review_required" | "checks_failed" | "needs_more_evidence"
            ) {
                candidate_state
            } else {
                "failed"
            };
            self.db.execute(
                "UPDATE feedback SET state=?2 WHERE id=?1",
                params![feedback_id, state],
            )?;
        } else if error.is_some() {
            self.feedback(&format!("failure:{id}"),"A harness task failed. Inspect its local result and propose a bounded regression fix.")?;
        }
        Ok(())
    }
    pub fn cancel(&self, id: &str) -> Result<Job> {
        let changed=self.db.execute("UPDATE jobs SET state='cancelled',lease=NULL,updated=?2 WHERE id=?1 AND state IN ('queued','running')",params![id,now()])?;
        if changed == 0 {
            bail!("only queued or running jobs can be cancelled");
        }
        self.event(
            id,
            "cancelled",
            "Cancellation requested; worker must acknowledge by stopping",
            now(),
        )?;
        self.get(id)
    }
    pub fn feedback(&self, source: &str, text: &str) -> Result<Value> {
        ensure!(
            !text.trim().is_empty() && text.len() <= 8000 && source.len() <= 200,
            "invalid feedback"
        );
        let id = Uuid::new_v4().to_string();
        let inserted=self.db.execute("INSERT OR IGNORE INTO feedback(id,source,text,state,created) VALUES(?1,?2,?3,'observed',?4)",params![id,source,text,now()])?;
        let count: i64 = self.db.query_row(
            "SELECT COUNT(*) FROM jobs WHERE key LIKE 'improve:%' AND created>?1",
            [now() - 86400],
            |r| r.get(0),
        )?;
        let mut candidate = None;
        if inserted == 1 && self.auto_improve && count < 2 {
            let job = self.submit(JobSpec {
                key: format!("improve:{id}"),
                title: "Investigate feedback and propose a bounded fix".into(),
                prompt: text.into(),
                runtime: "improve".into(),
                node: Some("macos-node".into()),
                execution: None,
            })?;
            self.db
                .execute("UPDATE feedback SET state='queued' WHERE id=?1", [&id])?;
            candidate = Some(job.id);
        }
        Ok(json!({"recorded":true,"source":source,"improvement_job":candidate}))
    }
    pub fn snapshot(&self) -> Result<Value> {
        self.expire(now())?;
        let mut jobs = self.jobs()?;
        for job in &mut jobs {
            job.lease = None;
        }
        let mut s = self
            .db
            .prepare("SELECT id,node,runtimes,resource,seen FROM workers ORDER BY id")?;
        let workers=s.query_map([],|r|{let seen:i64=r.get(4)?;Ok(json!({"id":r.get::<_,String>(0)?,"node":r.get::<_,String>(1)?,"runtimes":serde_json::from_str::<Value>(&r.get::<_,String>(2)?).unwrap_or_default(),"resource":r.get::<_,String>(3)?,"seen":seen,"online":now()-seen<25}))})?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut s = self.db.prepare(
            "SELECT id,source,text,state,created FROM feedback ORDER BY created DESC LIMIT 100",
        )?;
        let feedback=s.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"source":r.get::<_,String>(1)?,"text":r.get::<_,String>(2)?,"state":r.get::<_,String>(3)?,"created":r.get::<_,i64>(4)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(
            json!({"jobs":jobs,"workers":workers,"feedback":feedback,"time":now(),"version":env!("CARGO_PKG_VERSION")}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn spec() -> JobSpec {
        JobSpec {
            key: "one".into(),
            title: "test".into(),
            prompt: "test".into(),
            runtime: "hermes".into(),
            node: None,
            execution: None,
        }
    }
    fn store() -> Store {
        Store::open(Path::new(":memory:")).unwrap()
    }
    #[test]
    fn dedup_binds_content() {
        let s = store();
        let a = s.submit(spec()).unwrap();
        assert_eq!(a.id, s.submit(spec()).unwrap().id);
        let mut b = spec();
        b.prompt = "different".into();
        assert!(s.submit(b).is_err());
    }
    #[test]
    fn improvement_budget_and_no_recursive_failure() {
        let mut s = store();
        s.auto_improve = true;
        s.feedback("user:a", "Improve the task status label")
            .unwrap();
        s.feedback("user:a", "Improve the task status label")
            .unwrap();
        s.feedback("user:b", "Improve spacing").unwrap();
        s.feedback("user:c", "Improve colors").unwrap();
        assert_eq!(s.jobs().unwrap().len(), 2);
        let j = s
            .claim("improver", "macos-node", &["improve".into()], "r", 100)
            .unwrap()
            .unwrap();
        s.finish(
            &j.id,
            j.lease.as_ref().unwrap(),
            "",
            Some("candidate failed"),
            101,
        )
        .unwrap();
        assert_eq!(s.jobs().unwrap().len(), 2);
        assert_eq!(
            s.snapshot().unwrap()["feedback"].as_array().unwrap().len(),
            3
        );
    }
    #[test]
    fn lease_fences_cancel_and_duplicate_completion() {
        let mut s = store();
        s.submit(spec()).unwrap();
        let j = s
            .claim("w", "mac", &["hermes".into()], "ollama", 100)
            .unwrap()
            .unwrap();
        assert!(
            s.claim("other", "mac", &["hermes".into()], "ollama", 101)
                .unwrap()
                .is_none()
        );
        s.cancel(&j.id).unwrap();
        assert!(!s.heartbeat(&j.id, j.lease.as_ref().unwrap(), 102).unwrap());
        assert!(
            s.finish(&j.id, j.lease.as_ref().unwrap(), "stale", None, 102)
                .is_err()
        );
    }
    #[test]
    fn expired_jobs_are_not_replayed() {
        let mut s = store();
        s.submit(spec()).unwrap();
        let j = s
            .claim("w", "mac", &["hermes".into()], "ollama", 100)
            .unwrap()
            .unwrap();
        assert!(!s.heartbeat(&j.id, j.lease.as_ref().unwrap(), 161).unwrap());
        assert!(
            s.claim("w2", "mac", &["hermes".into()], "ollama", 161)
                .unwrap()
                .is_none()
        );
        assert_eq!(s.get(&j.id).unwrap().state, "needs_review");
        assert!(
            s.finish(&j.id, j.lease.as_ref().unwrap(), "late", None, 161)
                .is_err()
        );
    }
    #[test]
    fn restart_preserves_jobs_and_routes_by_capability() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("state.db");
        let s = Store::open(&p).unwrap();
        let mut a = spec();
        a.node = Some("windows-node".into());
        let id = s.submit(a).unwrap().id;
        drop(s);
        let mut s = Store::open(&p).unwrap();
        assert!(
            s.claim("m", "mac", &["hermes".into()], "r", 100)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            s.claim("l", "windows-node", &["hermes".into()], "r", 100)
                .unwrap()
                .unwrap()
                .id,
            id
        );
    }
}
