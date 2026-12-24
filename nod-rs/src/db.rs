use crate::util::{iso_now, uuid};
use postgres::NoTls;
use r2d2::{Pool, PooledConnection};
use r2d2_postgres::PostgresConnectionManager;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Duration;

type Manager = PostgresConnectionManager<NoTls>;
type Client = PooledConnection<Manager>;

pub struct Store {
    pool: Pool<Manager>,
    pub directory: PathBuf,
    schema: Option<String>,
    url: String,
    pub health: crate::api::model_health::Book,
}

pub struct TurnLease {
    client: postgres::Client,
    key: i64,
}

pub struct ApprovalReceipt {
    id: String,
    owner: String,
    kind: String,
    action: Value,
    record: Value,
    reason: Option<String>,
    url: String,
    schema: Option<String>,
    finished: bool,
}

impl ApprovalReceipt {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn action(&self) -> &Value {
        &self.action
    }

    pub fn note(&mut self, fields: &Value) {
        merge(&mut self.record, fields);
    }
}

impl Drop for ApprovalReceipt {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mut config: postgres::Config = match self.url.parse() {
            Ok(cfg) => cfg,
            Err(_) => return,
        };
        if let Some(schema) = &self.schema {
            config.options(&format!("-c search_path={}", quoted(schema)));
        }
        let Ok(mut client) = config.connect(NoTls) else {
            return;
        };
        let now = iso_now();
        let _ = client.execute(
            "UPDATE docs SET body = body || jsonb_build_object('status', 'uncertain', 'decidedAt', $3::text), updated_at = $3 WHERE collection = 'approvals' AND id = $1 AND body->>'owner' = $2 AND body->>'status' = 'executing'",
            &[&self.id, &self.owner, &now],
        );
    }
}

pub struct TrustApprovalReceipt {
    id: String,
    owner: String,
    url: String,
    schema: Option<String>,
    finished: bool,
}

impl Drop for TrustApprovalReceipt {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mut config: postgres::Config = match self.url.parse() {
            Ok(cfg) => cfg,
            Err(_) => return,
        };
        if let Some(schema) = &self.schema {
            config.options(&format!("-c search_path={}", quoted(schema)));
        }
        let Ok(mut client) = config.connect(NoTls) else {
            return;
        };
        let now = iso_now();
        let _ = client.execute(
            "UPDATE docs SET body = body || jsonb_build_object('status', 'uncertain', 'uncertainAt', $3::text), updated_at = $3 WHERE collection = 'trust_approvals' AND id = $1 AND body->>'owner' = $2 AND body->>'status' = 'executing'",
            &[&self.id, &self.owner, &now],
        );
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalClaimError {
    NotFound,
    Conflict(String),
    Internal(String),
}

impl TurnLease {
    pub const WAIT: Duration = Duration::from_secs(30 * 60);
    pub const QUEUE: usize = 8;
}

impl Drop for TurnLease {
    fn drop(&mut self) {
        let _ = self
            .client
            .query_one("SELECT pg_advisory_unlock($1)", &[&self.key]);
    }
}

impl Store {
    pub fn open() -> Result<Self, String> {
        Self::open_at(data_directory())
    }

    pub fn open_at(directory: PathBuf) -> Result<Self, String> {
        #[cfg(test)]
        {
            Self::build(&database_url()?, directory, Some(isolated_schema()))
        }
        #[cfg(not(test))]
        {
            Self::build(&database_url()?, directory, None)
        }
    }

    #[cfg(any(feature = "desktop", test))]
    pub fn open_database(url: &str, directory: PathBuf) -> Result<Self, String> {
        Self::build(url, directory, None)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, String> {
        Self::build(
            &database_url()?,
            std::env::temp_dir(),
            Some(isolated_schema()),
        )
    }

    fn build(url: &str, directory: PathBuf, schema: Option<String>) -> Result<Self, String> {
        let mut config: postgres::Config = url.parse().map_err(|_| {
            "The database URL is not a valid PostgreSQL connection string.".to_string()
        })?;
        config.application_name("nod");
        config.connect_timeout(Duration::from_secs(10));
        if let Some(schema) = &schema {
            config.options(&format!("-c search_path={}", quoted(schema)));
        }
        let manager = PostgresConnectionManager::new(config, NoTls);
        let pool = Pool::builder()
            .max_size(pool_size())
            .min_idle(Some(pool_size().min(IDLE_CONNECTIONS)))
            .connection_timeout(Duration::from_secs(10))
            .build(manager)
            .map_err(|error| format!("Could not open the database pool: {error}"))?;
        let store = Self {
            pool,
            directory,
            schema,
            url: url.to_string(),
            health: Default::default(),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn cache_scope(&self) -> String {
        format!(
            "{}|{}",
            self.directory.display(),
            self.schema.as_deref().unwrap_or_default()
        )
    }

    fn connect(&self) -> Result<Client, String> {
        self.pool
            .get()
            .map_err(|error| format!("The database is unavailable: {error}"))
    }

    fn init_schema(&self) -> Result<(), String> {
        let mut client = self.connect()?;
        if let Some(schema) = &self.schema {
            client
                .batch_execute(&format!("CREATE SCHEMA IF NOT EXISTS {}", quoted(schema)))
                .map_err(|error| format!("Could not prepare the database: {}", describe(&error)))?;
        }
        client
            .batch_execute(
                "CREATE TABLE IF NOT EXISTS docs(
                    collection TEXT NOT NULL,
                    id TEXT NOT NULL,
                    seq BIGSERIAL NOT NULL,
                    body JSONB NOT NULL,
                    updated_at TEXT NOT NULL,
                    PRIMARY KEY(collection,id)
                 );
                 CREATE INDEX IF NOT EXISTS docs_order ON docs(collection,seq);
                 CREATE INDEX IF NOT EXISTS docs_messages_thread
                    ON docs((body->>'threadId'))
                    WHERE collection='messages';
                 CREATE INDEX IF NOT EXISTS docs_messages_created
                    ON docs((body->>'createdAt'),id)
                    WHERE collection='messages';
                 CREATE INDEX IF NOT EXISTS docs_turns_thread
                    ON docs((body->>'threadId'))
                    WHERE collection='turns';
                 CREATE INDEX IF NOT EXISTS docs_turns_status
                    ON docs((body->>'status'))
                    WHERE collection='turns';
                 CREATE INDEX IF NOT EXISTS docs_turns_task
                    ON docs((body->>'taskId'))
                    WHERE collection='turns';
                 CREATE INDEX IF NOT EXISTS docs_tasks_state
                    ON docs((body->>'state'))
                    WHERE collection='tasks';
                 CREATE INDEX IF NOT EXISTS docs_tasks_thread
                    ON docs((body->>'threadId'))
                    WHERE collection='tasks';
                 DROP INDEX IF EXISTS docs_schedules_agent;
                 CREATE INDEX IF NOT EXISTS docs_schedules_bot
                    ON docs((body->>'botId'))
                    WHERE collection='schedules';
                 CREATE INDEX IF NOT EXISTS docs_schedule_runs_schedule
                    ON docs((body->>'scheduleId'))
                    WHERE collection='schedule-runs';
                 CREATE INDEX IF NOT EXISTS docs_schedule_runs_status
                    ON docs((body->>'status'))
                    WHERE collection='schedule-runs';
                 CREATE INDEX IF NOT EXISTS docs_owner_newest
                    ON docs(collection,(body->>'owner'),(body->>'createdAt') DESC,id DESC);
                 CREATE INDEX IF NOT EXISTS docs_approvals_thread
                    ON docs((body->>'threadId'))
                    WHERE collection='approvals';
                 CREATE INDEX IF NOT EXISTS docs_messages_task
                    ON docs((body->>'taskId'))
                    WHERE collection='messages';
                 CREATE INDEX IF NOT EXISTS docs_messages_turn
                    ON docs((body->>'turnId'))
                    WHERE collection='messages';
                 CREATE INDEX IF NOT EXISTS docs_turns_task
                    ON docs((body->>'taskId'))
                    WHERE collection='turns';
                 CREATE INDEX IF NOT EXISTS docs_turns_session
                    ON docs((body->>'sessionId'))
                    WHERE collection='turns';
                 CREATE INDEX IF NOT EXISTS docs_messages_text_search
                    ON docs USING gin (to_tsvector('english',coalesce(body->>'text','')))
                    WHERE collection='messages';
                 CREATE INDEX IF NOT EXISTS docs_outbox_state
                    ON docs((body->>'state'))
                    WHERE collection='channel_outbox';
                 CREATE INDEX IF NOT EXISTS docs_outbox_provider_message
                    ON docs((body->>'providerMessageId'))
                    WHERE collection='channel_outbox';
                 CREATE INDEX IF NOT EXISTS docs_inbox_provider_received
                    ON docs((body->>'provider'),(body->>'receivedAt') DESC NULLS LAST,id DESC)
                    WHERE collection='channel_inbox';
                 CREATE INDEX IF NOT EXISTS docs_artifacts_group
                    ON docs((body->>'groupId'))
                    WHERE collection='artifacts';
                 DROP INDEX IF EXISTS docs_artifacts_created;
                 CREATE INDEX IF NOT EXISTS docs_artifacts_created_group
                    ON docs((body->>'createdAt'),(COALESCE(NULLIF(body->>'groupId',''), id)))
                    WHERE collection='artifacts';
                 CREATE INDEX IF NOT EXISTS docs_artifacts_source
                    ON docs((body->>'threadId'),(body->>'sourcePath'))
                    WHERE collection='artifacts';
                 CREATE INDEX IF NOT EXISTS docs_pages_artifact
                    ON docs((body->>'artifactId'))
                    WHERE collection='pages';
                 CREATE INDEX IF NOT EXISTS docs_page_versions_page
                    ON docs((body->>'pageId'))
                    WHERE collection='page_versions';
                 CREATE INDEX IF NOT EXISTS docs_job_events_kind
                    ON docs((body->>'owner'),(body->>'kind'),(body->>'createdAt'))
                    WHERE collection='job_events';
                 CREATE TABLE IF NOT EXISTS settings(
                    key TEXT PRIMARY KEY,
                    body JSONB NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS counters(
                    name TEXT PRIMARY KEY,
                    value BIGINT NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS blobs(
                    id TEXT PRIMARY KEY,
                    body BYTEA NOT NULL,
                    created_at TEXT NOT NULL
                 );",
            )
            .map_err(|error| format!("Could not prepare the database: {}", describe(&error)))?;
        client
            .batch_execute(
                "UPDATE docs a SET body = a.body || jsonb_strip_nulls(jsonb_build_object(
                        'groupId', p.id,
                        'version', COALESCE(p.body->'revision', '1'::jsonb),
                        'title', NULLIF(p.body->>'title', '')))
                 FROM docs p
                 WHERE a.collection='artifacts' AND p.collection='pages'
                   AND p.body->>'artifactId' = a.id
                   AND COALESCE(a.body->>'groupId', '') = ''
                   AND (p.body->>'owner' IS NULL OR a.body->>'owner' IS NULL
                        OR p.body->>'owner' = a.body->>'owner');
                 UPDATE docs a SET body = a.body || jsonb_build_object(
                        'groupId', v.body->>'pageId',
                        'version', COALESCE(v.body->'revision', '1'::jsonb))
                 FROM docs v
                 WHERE a.collection='artifacts' AND v.collection='page_versions'
                   AND v.body->>'artifactId' = a.id
                   AND COALESCE(v.body->>'pageId', '') <> ''
                   AND COALESCE(a.body->>'groupId', '') = ''
                   AND (v.body->>'owner' IS NULL OR a.body->>'owner' IS NULL
                        OR v.body->>'owner' = a.body->>'owner');",
            )
            .map_err(|error| format!("Could not prepare the database: {}", describe(&error)))
    }

    fn execute(
        &self,
        sql: &str,
        params: &[&(dyn postgres::types::ToSql + Sync)],
    ) -> Result<u64, String> {
        let mut client = self.connect()?;
        client
            .execute(sql, params)
            .map_err(|error| format!("The database failed: {}", describe(&error)))
    }

    pub fn put(&self, collection: &str, id: &str, body: &Value) -> Result<(), String> {
        let updated = iso_now();
        self.execute(
            "INSERT INTO docs(collection,id,body,updated_at) VALUES($1,$2,$3,$4)
             ON CONFLICT(collection,id) DO UPDATE SET body=EXCLUDED.body, updated_at=EXCLUDED.updated_at",
            &[&collection, &id, body, &updated],
        )
        .map(|_| ())
    }

    pub fn put_once(&self, collection: &str, id: &str, body: &Value) -> Result<bool, String> {
        let updated = iso_now();
        self.execute(
            "INSERT INTO docs(collection,id,body,updated_at) VALUES($1,$2,$3,$4)
             ON CONFLICT(collection,id) DO NOTHING",
            &[&collection, &id, body, &updated],
        )
        .map(|changed| changed > 0)
    }

    pub fn try_get(&self, collection: &str, id: &str) -> Result<Option<Value>, String> {
        let mut client = self.connect()?;
        client
            .query_opt(
                "SELECT body FROM docs WHERE collection=$1 AND id=$2",
                &[&collection, &id],
            )
            .map(|row| row.map(|row| row.get(0)))
            .map_err(read_failure)
    }

    pub fn get(&self, collection: &str, id: &str) -> Option<Value> {
        report("read", self.try_get(collection, id)).flatten()
    }

    pub fn exists(&self, collection: &str, id: &str) -> bool {
        self.get(collection, id).is_some()
    }

    pub fn try_pairs(&self, collection: &str) -> Result<Vec<(String, Value)>, String> {
        let mut client = self.connect()?;
        client
            .query(
                "SELECT id, body FROM docs WHERE collection=$1 ORDER BY seq",
                &[&collection],
            )
            .map(|rows| {
                rows.into_iter()
                    .map(|row| (row.get(0), row.get(1)))
                    .collect()
            })
            .map_err(read_failure)
    }

    pub fn pairs(&self, collection: &str) -> Vec<(String, Value)> {
        report("read", self.try_pairs(collection)).unwrap_or_default()
    }

    pub fn on_or_after_day(
        &self,
        collection: &str,
        fields: &[&str],
        day: &str,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        let columns: Vec<String> = fields
            .iter()
            .map(|field| format!("body->>'{field}'"))
            .collect();
        let sql = format!(
            "SELECT body FROM docs WHERE collection=$1 AND COALESCE({}) >= $2 ORDER BY seq",
            columns.join(", ")
        );
        client
            .query(&sql, &[&collection, &day])
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn all(&self, collection: &str) -> Vec<Value> {
        self.pairs(collection)
            .into_iter()
            .map(|(_, value)| value)
            .collect()
    }

    pub fn try_delete(&self, collection: &str, id: &str) -> Result<bool, String> {
        self.execute(
            "DELETE FROM docs WHERE collection=$1 AND id=$2",
            &[&collection, &id],
        )
        .map(|count| count > 0)
    }

    pub fn delete(&self, collection: &str, id: &str) -> bool {
        report("delete", self.try_delete(collection, id)).unwrap_or(false)
    }

    pub fn job_events_since(
        &self,
        owner: &str,
        kind: &str,
        since: &str,
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs WHERE collection='job_events' AND body->>'owner'=$1 \
                 AND body->>'kind'=$2 AND body->>'createdAt'>=$3 \
                 ORDER BY body->>'createdAt' DESC LIMIT $4",
                &[&owner, &kind, &since, &limit],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn job_events_oldest(
        &self,
        owner: &str,
        kind: &str,
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs WHERE collection='job_events' AND body->>'owner'=$1 \
                 AND body->>'kind'=$2 ORDER BY body->>'createdAt', id LIMIT $3",
                &[&owner, &kind, &limit],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn prune_job_events(&self, owner: &str, source: &str, before: &str) -> Result<u64, String> {
        self.execute(
            "DELETE FROM docs WHERE collection='job_events' AND body->>'owner'=$1 \
             AND body->>'source'=$2 AND body->>'createdAt'<$3",
            &[&owner, &source, &before],
        )
    }

    pub fn trim_collection(
        &self,
        collection: &str,
        owner: &str,
        before: &str,
        keep: i64,
    ) -> Result<u64, String> {
        self.execute(
            "DELETE FROM docs WHERE collection=$1 AND body->>'owner'=$2 AND (\
                body->>'createdAt'<$3 OR id NOT IN (\
                    SELECT id FROM docs WHERE collection=$1 AND body->>'owner'=$2 \
                    ORDER BY seq DESC LIMIT $4))",
            &[&collection, &owner, &before, &keep],
        )
    }

    pub fn try_clear(&self, collection: &str) -> Result<(), String> {
        self.execute("DELETE FROM docs WHERE collection=$1", &[&collection])
            .map(|_| ())
    }

    pub fn clear(&self, collection: &str) {
        report("delete", self.try_clear(collection));
    }

    pub fn try_matching_any(
        &self,
        collection: &str,
        fields: &[(&str, &[String])],
    ) -> Result<Vec<Value>, String> {
        let wanted: Vec<(&str, &[String])> = fields
            .iter()
            .copied()
            .filter(|(_, values)| !values.is_empty())
            .collect();
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let mut sql = String::from("SELECT body FROM docs WHERE collection=$1 AND (");
        let mut params: Vec<&(dyn postgres::types::ToSql + Sync)> = vec![&collection];
        for (index, (field, values)) in wanted.iter().enumerate() {
            if index > 0 {
                sql.push_str(" OR ");
            }
            let column = if *field == "id" {
                "id".to_string()
            } else {
                format!("body->>'{}'", field.replace('\'', ""))
            };
            sql.push_str(&format!("{column} = ANY(${})", index + 2));
            params.push(values);
        }
        sql.push_str(") ORDER BY seq");
        let mut client = self.connect()?;
        client
            .query(&sql, &params)
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn try_thread_messages(
        &self,
        thread_id: &str,
        cleared_at: &str,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs WHERE collection='messages' AND body->>'threadId'=$1
                   AND (body->'hiddenAt' IS NULL OR body->'hiddenAt'='null'::jsonb)
                   AND ($2::text='' OR coalesce(body->>'taskId','')<>'' OR body->>'createdAt' >= $2)
                 ORDER BY seq",
                &[&thread_id, &cleared_at],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn patch(
        &self,
        collection: &str,
        id: &str,
        patch: &Value,
    ) -> Result<Option<Value>, String> {
        let mut client = self.connect()?;
        let mut transaction = client.transaction().map_err(read_failure)?;
        let Some(row) = transaction
            .query_opt(
                "SELECT body FROM docs WHERE collection=$1 AND id=$2 FOR UPDATE",
                &[&collection, &id],
            )
            .map_err(read_failure)?
        else {
            return Ok(None);
        };
        let mut current: Value = row.get(0);
        merge(&mut current, patch);
        let updated = iso_now();
        transaction
            .execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection=$1 AND id=$2",
                &[&collection, &id, &current, &updated],
            )
            .map_err(read_failure)?;
        transaction.commit().map_err(read_failure)?;
        Ok(Some(current))
    }

    pub fn save_changes(
        &self,
        collection: &str,
        id: &str,
        before: &Value,
        after: &Value,
    ) -> Result<(), String> {
        let (Some(old), Some(new)) = (before.as_object(), after.as_object()) else {
            return Err(format!("The saved {collection} record is not an object."));
        };
        let changed: serde_json::Map<String, Value> = new
            .iter()
            .filter(|(key, value)| old.get(*key) != Some(*value))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let removed: Vec<String> = old
            .keys()
            .filter(|key| !new.contains_key(*key))
            .cloned()
            .collect();
        if changed.is_empty() && removed.is_empty() {
            return Ok(());
        }
        let updated = self.execute(
            "UPDATE docs SET body=(body - $3::text[]) || $4, updated_at=$5 WHERE collection=$1 AND id=$2",
            &[&collection, &id, &removed, &Value::Object(changed), &iso_now()],
        )?;
        if updated == 0 {
            return Err(format!("The saved {collection} record is no longer there."));
        }
        Ok(())
    }

    pub fn try_newest_in_thread(
        &self,
        collection: &str,
        thread_id: &str,
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs WHERE collection=$1 AND body->>'threadId'=$2
                 ORDER BY body->>'createdAt' DESC, id DESC LIMIT $3",
                &[&collection, &thread_id, &limit],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn try_thread_has_status(
        &self,
        collection: &str,
        thread_id: &str,
        statuses: &[String],
    ) -> Result<bool, String> {
        let mut client = self.connect()?;
        client
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM docs WHERE collection=$1 AND body->>'threadId'=$2
                 AND body->>'status' = ANY($3))",
                &[&collection, &thread_id, &statuses],
            )
            .map(|row| row.get(0))
            .map_err(read_failure)
    }

    pub fn newest_in_thread(&self, collection: &str, thread_id: &str, limit: i64) -> Vec<Value> {
        report(
            "read",
            self.try_newest_in_thread(collection, thread_id, limit),
        )
        .unwrap_or_default()
    }

    pub fn try_newest_by_field(
        &self,
        collection: &str,
        field: &str,
        value: &str,
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let column: String = field
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let sql = format!(
            "SELECT body FROM docs WHERE collection=$1 AND body->>'{column}'=$2
             ORDER BY body->>'createdAt' DESC, id DESC LIMIT $3"
        );
        let mut client = self.connect()?;
        client
            .query(&sql, &[&collection, &value, &limit])
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn newest_by_field(
        &self,
        collection: &str,
        field: &str,
        value: &str,
        limit: i64,
    ) -> Vec<Value> {
        report(
            "read",
            self.try_newest_by_field(collection, field, value, limit),
        )
        .unwrap_or_default()
    }

    pub fn newest_by_field_ordered(
        &self,
        collection: &str,
        field: &str,
        value: &str,
        order: &str,
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let clean =
            |name: &str| -> String { name.chars().filter(|c| c.is_ascii_alphanumeric()).collect() };
        let sql = format!(
            "SELECT body FROM docs WHERE collection=$1 AND body->>'{}'=$2
             ORDER BY body->>'{}' DESC NULLS LAST, id DESC LIMIT $3",
            clean(field),
            clean(order)
        );
        let mut client = self.connect()?;
        client
            .query(&sql, &[&collection, &value, &limit])
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn matching_pair(
        &self,
        collection: &str,
        first: (&str, &str),
        second: (&str, &str),
    ) -> Vec<Value> {
        let Ok(mut client) = self.connect() else {
            return Vec::new();
        };
        let clean =
            |name: &str| -> String { name.chars().filter(|c| c.is_ascii_alphanumeric()).collect() };
        let sql = format!(
            "SELECT body FROM docs WHERE collection=$1 AND body->>'{}'=$2 AND body->>'{}'=$3 ORDER BY seq",
            clean(first.0),
            clean(second.0)
        );
        client
            .query(&sql, &[&collection, &first.1, &second.1])
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .unwrap_or_default()
    }

    pub fn schedule_runs_page(
        &self,
        owner: &str,
        schedule_id: Option<&str>,
        before: Option<(&str, &str)>,
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let (before_at, before_id) = before.unwrap_or(("", ""));
        let has_before = before.is_some();
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs
                 WHERE collection='schedule-runs'
                   AND (body->>'owner' IS NULL OR body->>'owner'=$1)
                   AND ($2::text IS NULL OR body->>'scheduleId'=$2)
                   AND (NOT $3::boolean OR (body->>'createdAt', id) < ($4::text, $5::text))
                 ORDER BY body->>'createdAt' DESC, id DESC LIMIT $6",
                &[
                    &owner,
                    &schedule_id,
                    &has_before,
                    &before_at,
                    &before_id,
                    &limit,
                ],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn latest_verified_observation(
        &self,
        owner: &str,
        schedule_id: &str,
    ) -> Result<Option<Value>, String> {
        let mut client = self.connect()?;
        client
            .query_opt(
                "SELECT body->'observation' FROM docs
                 WHERE collection='schedule-runs'
                   AND body->>'scheduleId'=$1
                   AND (body->>'owner' IS NULL OR body->>'owner'=$2)
                   AND body->'observation'->>'status'='verified'
                 ORDER BY body->'observation'->>'checkedAt' DESC NULLS LAST LIMIT 1",
                &[&schedule_id, &owner],
            )
            .map(|row| row.map(|row| row.get(0)))
            .map_err(read_failure)
    }

    pub fn latest_artifacts_page(
        &self,
        owner: &str,
        newest_first: bool,
        after: Option<(&str, &str)>,
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let (after_key, after_group) = after.unwrap_or(("", ""));
        let has_after = after.is_some();
        let (compare, order) = if newest_first {
            ("<", "DESC")
        } else {
            (">", "ASC")
        };
        let sql = format!(
            "SELECT a.body FROM docs a
             WHERE a.collection='artifacts' AND (a.body->>'owner' IS NULL OR a.body->>'owner'=$1)
               AND (NOT $2::boolean OR (COALESCE(a.body->>'createdAt',''), COALESCE(NULLIF(a.body->>'groupId',''), a.id)) {compare} ($3::text, $4::text))
               AND NOT EXISTS (
                 SELECT 1 FROM docs b
                 WHERE b.collection='artifacts' AND (b.body->>'owner' IS NULL OR b.body->>'owner'=$1)
                   AND (b.body->>'groupId' = COALESCE(NULLIF(a.body->>'groupId',''), a.id)
                        OR (COALESCE(b.body->>'groupId','')='' AND b.id = COALESCE(NULLIF(a.body->>'groupId',''), a.id)))
                   AND b.id <> a.id
                   AND (CASE WHEN jsonb_typeof(b.body->'version')='number' THEN (b.body->>'version')::numeric ELSE 1 END,
                        b.body->>'createdAt', b.id)
                     > (CASE WHEN jsonb_typeof(a.body->'version')='number' THEN (a.body->>'version')::numeric ELSE 1 END,
                        a.body->>'createdAt', a.id))
             ORDER BY COALESCE(a.body->>'createdAt','') {order}, COALESCE(NULLIF(a.body->>'groupId',''), a.id) {order}
             LIMIT $5"
        );
        let mut client = self.connect()?;
        client
            .query(
                &sql,
                &[&owner, &has_after, &after_key, &after_group, &limit],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn latest_per_group(&self, collection: &str, owner: &str) -> Vec<Value> {
        let Ok(mut client) = self.connect() else {
            return Vec::new();
        };
        client
            .query(
                "SELECT DISTINCT ON (g) body FROM (
                    SELECT body, COALESCE(NULLIF(body->>'groupId',''), id) AS g,
                           CASE WHEN jsonb_typeof(body->'version')='number'
                                THEN (body->>'version')::numeric ELSE 1 END AS v
                    FROM docs
                    WHERE collection=$1 AND (body->>'owner' IS NULL OR body->>'owner'=$2)
                 ) latest
                 ORDER BY g, v DESC, body->>'createdAt' DESC",
                &[&collection, &owner],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .unwrap_or_default()
    }

    pub fn newest_in_collection(&self, collection: &str, limit: i64) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs WHERE collection=$1
                 ORDER BY body->>'createdAt' DESC, id DESC LIMIT $2",
                &[&collection, &limit],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn thread_window(
        &self,
        thread_id: &str,
        range: (Option<&str>, Option<&str>),
        newest_first: bool,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        let order = if newest_first {
            "ORDER BY body->>'createdAt' DESC, id DESC"
        } else {
            "ORDER BY body->>'createdAt', id"
        };
        let sql = format!(
            "SELECT body FROM docs WHERE collection='messages' AND body->>'threadId'=$1
               AND coalesce(body->>'hiddenAt','')=''
               AND ($2::text IS NULL OR body->>'createdAt' >= $2)
               AND ($3::text IS NULL OR body->>'createdAt' < $3)
             {order} LIMIT $4 OFFSET $5"
        );
        client
            .query(&sql, &[&thread_id, &range.0, &range.1, &limit, &offset])
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn newest_messages(&self, role: &str, limit: i64) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs WHERE collection='messages' AND body->>'role'=$1
                 ORDER BY body->>'createdAt' DESC, id DESC LIMIT $2",
                &[&role, &limit],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn newest_thread_messages(
        &self,
        role: &str,
        thread: &str,
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs WHERE collection='messages' AND body->>'role'=$1
                   AND body->>'threadId'=$2
                 ORDER BY body->>'createdAt' DESC, id DESC LIMIT $3",
                &[&role, &thread, &limit],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn messages_after(
        &self,
        role: &str,
        after: (&str, &str),
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs WHERE collection='messages' AND body->>'role'=$1
                   AND (body->>'createdAt', id) > ($2::text, $3::text)
                 ORDER BY body->>'createdAt', id LIMIT $4",
                &[&role, &after.0, &after.1, &limit],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn try_matching_field(
        &self,
        collection: &str,
        field: &str,
        values: &[String],
    ) -> Result<Vec<Value>, String> {
        if values.is_empty() {
            return Ok(Vec::new());
        }
        let mut client = self.connect()?;
        let column: String = field
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let sql = format!(
            "SELECT body FROM docs WHERE collection=$1 AND body->>'{column}' = ANY($2) ORDER BY seq"
        );
        client
            .query(&sql, &[&collection, &values])
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn matching_field(&self, collection: &str, field: &str, values: &[String]) -> Vec<Value> {
        report("read", self.try_matching_field(collection, field, values)).unwrap_or_default()
    }

    pub fn thread_page(
        &self,
        collection: &str,
        thread_id: &str,
        before: Option<(&str, Option<&str>)>,
        limit: i64,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        let rows = match before {
            None => client.query(
                "SELECT body FROM docs WHERE collection=$1 AND body->>'threadId'=$2
                 ORDER BY body->>'createdAt' DESC, id DESC LIMIT $3",
                &[&collection, &thread_id, &limit],
            ),
            Some((at, None)) => client.query(
                "SELECT body FROM docs WHERE collection=$1 AND body->>'threadId'=$2
                   AND body->>'createdAt' < $3
                 ORDER BY body->>'createdAt' DESC, id DESC LIMIT $4",
                &[&collection, &thread_id, &at, &limit],
            ),
            Some((at, Some(id))) => client.query(
                "SELECT body FROM docs WHERE collection=$1 AND body->>'threadId'=$2
                   AND (body->>'createdAt', id) < ($3::text, $4::text)
                 ORDER BY body->>'createdAt' DESC, id DESC LIMIT $5",
                &[&collection, &thread_id, &at, &id, &limit],
            ),
        };
        rows.map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn has_documents(&self) -> Result<bool, String> {
        let mut client = self.connect()?;
        client
            .query_one("SELECT EXISTS(SELECT 1 FROM docs)", &[])
            .map(|row| row.get::<_, bool>(0))
            .map_err(read_failure)
    }

    pub fn count(&self, collection: &str) -> Result<usize, String> {
        let mut client = self.connect()?;
        client
            .query_one(
                "SELECT COUNT(*) FROM docs WHERE collection=$1",
                &[&collection],
            )
            .map(|row| row.get::<_, i64>(0).max(0) as usize)
            .map_err(read_failure)
    }

    pub fn search(
        &self,
        collection: &str,
        thread: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<(Value, String)>, String> {
        let mut client = self.connect()?;
        let limit = i64::try_from(limit).unwrap_or(50);
        client
            .query(
            "SELECT body,
                    ts_headline('english',coalesce(body->>'text',''),websearch_to_tsquery('english',$3),
                        'StartSel=\"\", StopSel=\"\", MaxWords=35, MinWords=15, ShortWord=0')
             FROM docs
             WHERE collection=$1
               AND body->>'threadId'=$2
               AND coalesce(body->>'hiddenAt','')=''
               AND (to_tsvector('english',coalesce(body->>'text','')) @@ websearch_to_tsquery('english',$3)
                    OR strpos(lower(coalesce(body->>'text','')),lower($3))>0)
             ORDER BY (body->>'createdAt') DESC, id DESC
             LIMIT $4",
            &[&collection, &thread, &query, &limit],
        )
        .map(|rows| {
            rows.into_iter()
                .map(|row| (row.get(0), row.get(1)))
                .collect()
        })
        .map_err(read_failure)
    }

    #[allow(dead_code)]
    pub fn snippet(&self, text: &str, query: &str) -> Option<String> {
        let mut client = self.connect().ok()?;
        let row = client
            .query_one(
                "SELECT ts_headline('english',$1,websearch_to_tsquery('english',$2),
                    'StartSel=\"\", StopSel=\"\", MaxWords=35, MinWords=15, ShortWord=0')",
                &[&text, &query],
            )
            .ok()?;
        row.get(0)
    }

    pub fn try_setting(&self, key: &str) -> Result<Option<Value>, String> {
        let mut client = self.connect()?;
        client
            .query_opt("SELECT body FROM settings WHERE key=$1", &[&key])
            .map(|row| row.map(|row| row.get(0)))
            .map_err(read_failure)
    }

    pub fn setting(&self, key: &str) -> Option<Value> {
        report("read", self.try_setting(key)).flatten()
    }

    pub fn try_set_setting(&self, key: &str, value: &Value) -> Result<(), String> {
        self.execute(
            "INSERT INTO settings(key,body) VALUES($1,$2)
             ON CONFLICT(key) DO UPDATE SET body=EXCLUDED.body",
            &[&key, value],
        )
        .map(|_| ())
    }

    pub fn set_setting(&self, key: &str, value: &Value) {
        report("write", self.try_set_setting(key, value));
    }

    pub fn delete_setting(&self, key: &str) {
        report(
            "delete",
            self.execute("DELETE FROM settings WHERE key=$1", &[&key]),
        );
    }

    pub fn compact(&self) {
        if let Ok(mut client) = self.connect() {
            let _ = client.batch_execute("VACUUM (ANALYZE)");
        }
    }

    pub fn update_setting(&self, key: &str, patch: &Value) -> Value {
        let saved = match self.try_setting(key) {
            Ok(saved) => saved,
            Err(error) => {
                eprintln!("Could not read the {key} setting, so it was not changed: {error}");
                return json!({});
            }
        };
        let mut current = saved.unwrap_or_else(|| json!({}));
        merge(&mut current, patch);
        self.set_setting(key, &current);
        current
    }

    pub fn put_blob(&self, bytes: &[u8]) -> Result<String, String> {
        let id = uuid();
        let created = iso_now();
        self.execute(
            "INSERT INTO blobs(id,body,created_at) VALUES($1,$2,$3)",
            &[&id, &bytes, &created],
        )?;
        Ok(id)
    }

    pub fn try_blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        let mut client = self.connect()?;
        client
            .query_opt("SELECT body FROM blobs WHERE id=$1", &[&id])
            .map(|row| row.map(|row| row.get(0)))
            .map_err(read_failure)
    }

    pub fn blob_size(&self, id: &str) -> Result<Option<u64>, String> {
        let mut client = self.connect()?;
        client
            .query_opt("SELECT octet_length(body) FROM blobs WHERE id=$1", &[&id])
            .map(|row| row.map(|row| row.get::<_, i32>(0).max(0) as u64))
            .map_err(read_failure)
    }

    pub fn blob_range(&self, id: &str, from: u64, length: u64) -> Result<Vec<u8>, String> {
        let from = i32::try_from(from + 1).map_err(|_| "That file is too large.".to_string())?;
        let length = i32::try_from(length).map_err(|_| "That file is too large.".to_string())?;
        let mut client = self.connect()?;
        client
            .query_opt(
                "SELECT substring(body from $2::int for $3::int) FROM blobs WHERE id=$1",
                &[&id, &from, &length],
            )
            .map_err(read_failure)?
            .map(|row| row.get(0))
            .ok_or_else(|| "That file is no longer stored.".to_string())
    }

    pub fn get_blob(&self, id: &str) -> Option<Vec<u8>> {
        report("read", self.try_blob(id)).flatten()
    }

    pub fn messages_mentioning(&self, needles: &[String]) -> Result<Vec<Value>, String> {
        if needles.is_empty() {
            return Ok(Vec::new());
        }
        let patterns: Vec<String> = needles.iter().map(|needle| format!("%{needle}%")).collect();
        let mut client = self.connect()?;
        client
            .query(
                "SELECT body FROM docs WHERE collection='messages'
                 AND ((body->'attachments')::text LIKE ANY($1)
                   OR coalesce(body->>'text','') LIKE ANY($1))",
                &[&patterns],
            )
            .map(|rows| rows.into_iter().map(|row| row.get(0)).collect())
            .map_err(read_failure)
    }

    pub fn delete_blob(&self, id: &str) {
        let _ = self.execute("DELETE FROM blobs WHERE id=$1", &[&id]);
    }

    pub fn document_path(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }

    pub fn lock_turn(&self, key: &str) -> Result<TurnLease, String> {
        self.lock_turn_within(key, TurnLease::WAIT)
    }

    pub fn lock_turn_within(&self, key: &str, wait: Duration) -> Result<TurnLease, String> {
        static WAITING: std::sync::Mutex<std::collections::BTreeMap<i64, usize>> =
            std::sync::Mutex::new(std::collections::BTreeMap::new());
        let scope = match &self.schema {
            Some(schema) => format!("{schema}:{key}"),
            None => key.to_string(),
        };
        let mut hasher = Sha256::new();
        hasher.update(scope.as_bytes());
        let digest = hasher.finalize();
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&digest[..8]);
        let advisory = i64::from_be_bytes(bytes) & i64::MAX;
        {
            let mut waiting = WAITING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let count = waiting.entry(advisory).or_insert(0);
            if *count >= TurnLease::QUEUE {
                return Err(format!(
                    "{} turns are already waiting on this chat, so this turn did not run.",
                    TurnLease::QUEUE
                ));
            }
            *count += 1;
        }
        let locked = (|| {
            let mut client = postgres::Client::connect(&self.url, NoTls)
                .map_err(|error| format!("The database is unavailable: {}", describe(&error)))?;
            let timeout = format!("{}ms", wait.as_millis().max(1));
            client
                .query_one("SELECT set_config('lock_timeout', $1, false)", &[&timeout])
                .map_err(|error| {
                    format!(
                        "Could not limit the wait for this chat: {}",
                        describe(&error)
                    )
                })?;
            match client.query_one("SELECT pg_advisory_lock($1)", &[&advisory]) {
                Ok(_) => Ok(client),
                Err(error) => Err(match error.code() {
                    Some(&postgres::error::SqlState::LOCK_NOT_AVAILABLE) => {
                        let seconds = wait.as_millis().div_ceil(1000);
                        let waited = if seconds >= 60 {
                            format!("{} min", seconds / 60)
                        } else {
                            format!("{seconds} s")
                        };
                        format!(
                            "Another turn was still running on this chat after {waited}, so this turn did not run."
                        )
                    }
                    Some(&postgres::error::SqlState::T_R_DEADLOCK_DETECTED) => {
                        "Two chats were each waiting for the other's turn, so this turn did not run."
                            .to_string()
                    }
                    _ => format!("Could not lock the conversation: {}", describe(&error)),
                }),
            }
        })();
        {
            let mut waiting = WAITING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(count) = waiting.get_mut(&advisory) {
                *count -= 1;
                if *count == 0 {
                    waiting.remove(&advisory);
                }
            }
        }
        Ok(TurnLease {
            client: locked?,
            key: advisory,
        })
    }

    pub fn deny_approval_tx(
        &self,
        id: &str,
        owner: &str,
        reason: Option<&str>,
    ) -> Result<Value, ApprovalClaimError> {
        let mut client = self.connect().map_err(ApprovalClaimError::Internal)?;
        let mut transaction = client
            .transaction()
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
        let row = transaction
            .query_opt(
                "SELECT body FROM docs WHERE collection='approvals' AND id=$1 FOR UPDATE",
                &[&id],
            )
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
        let Some(row) = row else {
            return Err(ApprovalClaimError::NotFound);
        };
        let mut record: Value = row.get(0);
        if record.get("owner").and_then(Value::as_str) != Some(owner) {
            return Err(ApprovalClaimError::NotFound);
        }
        let status = record
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if status != "pending" {
            return Err(ApprovalClaimError::Conflict(format!(
                "This approval is already {status}."
            )));
        }
        let now = iso_now();
        if record
            .get("expiresAt")
            .and_then(Value::as_str)
            .is_some_and(|exp| exp <= now.as_str())
        {
            record["status"] = json!("expired");
            record["decidedAt"] = json!(now);
            let updated = transaction
                .execute(
                    "UPDATE docs SET body=$3, updated_at=$4 WHERE collection='approvals' AND id=$1 AND body->>'owner'=$2 AND body->>'status'='pending'",
                    &[&id, &owner, &record, &now],
                )
                .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
            if updated != 1 {
                return Err(ApprovalClaimError::Conflict(
                    "This approval was already updated.".to_string(),
                ));
            }
            transaction
                .commit()
                .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
            return Err(ApprovalClaimError::Conflict(
                "This approval expired. Ask Nod again.".to_string(),
            ));
        }
        record["status"] = json!("denied");
        record["decidedAt"] = json!(now);
        record["reason"] = match reason {
            Some(value) if !value.is_empty() => json!(value),
            _ => Value::Null,
        };
        let updated = transaction
            .execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection='approvals' AND id=$1 AND body->>'owner'=$2 AND body->>'status'='pending'",
                &[&id, &owner, &record, &now],
            )
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
        if updated != 1 {
            return Err(ApprovalClaimError::Conflict(
                "This approval was already used.".to_string(),
            ));
        }
        transaction
            .commit()
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
        Ok(record)
    }

    pub fn claim_approval_tx(
        &self,
        id: &str,
        owner: &str,
        expected_kind: Option<&str>,
        expected_hash: Option<&str>,
        expected_thread: Option<&str>,
        reason: Option<&str>,
    ) -> Result<ApprovalReceipt, ApprovalClaimError> {
        let mut client = self.connect().map_err(ApprovalClaimError::Internal)?;
        let mut transaction = client
            .transaction()
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
        let row = transaction
            .query_opt(
                "SELECT body FROM docs WHERE collection='approvals' AND id=$1 FOR UPDATE",
                &[&id],
            )
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
        let Some(row) = row else {
            return Err(ApprovalClaimError::NotFound);
        };
        let mut record: Value = row.get(0);
        if record.get("owner").and_then(Value::as_str) != Some(owner) {
            return Err(ApprovalClaimError::NotFound);
        }
        let status = record
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if status != "pending" {
            return Err(ApprovalClaimError::Conflict(format!(
                "This approval is already {status}."
            )));
        }
        let now = iso_now();
        if record
            .get("expiresAt")
            .and_then(Value::as_str)
            .is_some_and(|exp| exp <= now.as_str())
        {
            record["status"] = json!("expired");
            record["decidedAt"] = json!(now);
            let updated = transaction
                .execute(
                    "UPDATE docs SET body=$3, updated_at=$4 WHERE collection='approvals' AND id=$1 AND body->>'owner'=$2 AND body->>'status'='pending'",
                    &[&id, &owner, &record, &now],
                )
                .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
            if updated != 1 {
                return Err(ApprovalClaimError::Conflict(
                    "This approval was already updated.".to_string(),
                ));
            }
            transaction
                .commit()
                .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
            return Err(ApprovalClaimError::Conflict(
                "This approval expired. Ask Nod again.".to_string(),
            ));
        }
        let kind = record
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let hash = record
            .get("hash")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let thread = record
            .get("threadId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if expected_kind.is_some_and(|k| k != kind)
            || expected_hash.is_some_and(|h| h != hash)
            || expected_thread.is_some_and(|t| t != thread)
        {
            return Err(ApprovalClaimError::Conflict(
                "Approval does not match the requested action or conversation.".to_string(),
            ));
        }
        let claim_exists = transaction
            .query_opt(
                "SELECT 1 FROM docs WHERE collection='approval_claims' AND id=$1 FOR UPDATE",
                &[&id],
            )
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?
            .is_some();
        if claim_exists {
            record["status"] = json!("uncertain");
            record["decidedAt"] = json!(now);
            let _ = transaction.execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection='approvals' AND id=$1 AND body->>'owner'=$2 AND body->>'status'='pending'",
                &[&id, &owner, &record, &now],
            );
            transaction
                .commit()
                .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
            return Err(ApprovalClaimError::Conflict(
                "This approval was already used, and its outcome is uncertain.".to_string(),
            ));
        }
        let claim = json!({ "approvalId": id, "at": now, "kind": kind });
        let inserted = transaction
            .execute(
                "INSERT INTO docs(collection,id,body,updated_at) VALUES('approval_claims',$1,$2,$3) ON CONFLICT(collection,id) DO NOTHING",
                &[&id, &claim, &now],
            )
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
        if inserted != 1 {
            return Err(ApprovalClaimError::Conflict(
                "This approval was already used.".to_string(),
            ));
        }
        record["status"] = json!("executing");
        record["decidedAt"] = json!(now);
        record["reason"] = match reason {
            Some(value) if !value.is_empty() => json!(value),
            _ => Value::Null,
        };
        let updated = transaction
            .execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection='approvals' AND id=$1 AND body->>'owner'=$2 AND body->>'status'='pending'",
                &[&id, &owner, &record, &now],
            )
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
        if updated != 1 {
            return Err(ApprovalClaimError::Conflict(
                "This approval was already used.".to_string(),
            ));
        }
        transaction
            .commit()
            .map_err(|error| ApprovalClaimError::Internal(describe(&error)))?;
        let action = record.get("action").cloned().unwrap_or(Value::Null);
        Ok(ApprovalReceipt {
            id: id.to_string(),
            owner: owner.to_string(),
            kind,
            action,
            record,
            reason: reason.map(str::to_string),
            url: self.url.clone(),
            schema: self.schema.clone(),
            finished: false,
        })
    }

    pub fn finish_approval_tx(
        &self,
        mut receipt: ApprovalReceipt,
        status: &str,
        result: Value,
    ) -> Result<Value, String> {
        let mut client = self.connect()?;
        let mut transaction = client.transaction().map_err(|error| describe(&error))?;
        let now = iso_now();
        let mut next = receipt.record.clone();
        next["status"] = json!(status);
        next["decidedAt"] = json!(now);
        next["reason"] = match &receipt.reason {
            Some(value) if !value.is_empty() => json!(value),
            _ => Value::Null,
        };
        next["result"] = result;
        let updated = transaction
            .execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection='approvals' AND id=$1 AND body->>'owner'=$2 AND body->>'status'='executing'",
                &[&receipt.id, &receipt.owner, &next, &now],
            )
            .map_err(|error| describe(&error))?;
        if updated != 1 {
            return Err("Approval execution state could not be finalized.".to_string());
        }
        transaction.commit().map_err(|error| describe(&error))?;
        receipt.finished = true;
        Ok(next)
    }

    pub fn approve_trust_tx(
        &self,
        id: &str,
        owner: &str,
        token: &str,
        expires_at: &str,
    ) -> Result<(), String> {
        let mut client = self.connect()?;
        let mut transaction = client.transaction().map_err(|error| describe(&error))?;
        let row = transaction
            .query_opt(
                "SELECT body FROM docs WHERE collection='trust_approvals' AND id=$1 FOR UPDATE",
                &[&id],
            )
            .map_err(|error| describe(&error))?;
        let Some(row) = row else {
            return Err("Approval request not found.".to_string());
        };
        let mut record: Value = row.get(0);
        if record.get("owner").and_then(Value::as_str) != Some(owner) {
            return Err("Approval request belongs to a different owner.".to_string());
        }
        if record.get("status").and_then(Value::as_str) != Some("pending") {
            return Err("Approval request is no longer pending.".to_string());
        }
        let now = iso_now();
        if record
            .get("expiresAt")
            .and_then(Value::as_str)
            .is_some_and(|exp| exp <= now.as_str())
        {
            record["status"] = json!("expired");
            record["approved"] = json!(false);
            let _ = transaction.execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection='trust_approvals' AND id=$1 AND body->>'owner'=$2 AND body->>'status'='pending'",
                &[&id, &owner, &record, &now],
            );
            transaction.commit().map_err(|error| describe(&error))?;
            return Err("Approval request has expired.".to_string());
        }
        if let Some(obj) = record.as_object_mut() {
            obj.insert("status".to_string(), json!("approved"));
            obj.insert("approved".to_string(), json!(true));
            obj.insert("token".to_string(), json!(token));
            obj.insert("approvedAt".to_string(), json!(now));
            obj.insert("expiresAt".to_string(), json!(expires_at));
        }
        let updated = transaction
            .execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection='trust_approvals' AND id=$1 AND body->>'owner'=$2 AND body->>'status'='pending'",
                &[&id, &owner, &record, &now],
            )
            .map_err(|error| describe(&error))?;
        if updated != 1 {
            return Err("Approval request is no longer pending.".to_string());
        }
        transaction.commit().map_err(|error| describe(&error))?;
        Ok(())
    }

    pub fn deny_trust_tx(&self, id: &str, owner: &str) -> Result<(), String> {
        let mut client = self.connect()?;
        let mut transaction = client.transaction().map_err(|error| describe(&error))?;
        let row = transaction
            .query_opt(
                "SELECT body FROM docs WHERE collection='trust_approvals' AND id=$1 FOR UPDATE",
                &[&id],
            )
            .map_err(|error| describe(&error))?;
        let Some(row) = row else {
            return Ok(());
        };
        let mut record: Value = row.get(0);
        if record.get("owner").and_then(Value::as_str) != Some(owner) {
            return Err("Approval request belongs to a different owner.".to_string());
        }
        if record.get("status").and_then(Value::as_str) != Some("pending") {
            return Err("Approval request is no longer pending.".to_string());
        }
        let now = iso_now();
        if let Some(obj) = record.as_object_mut() {
            obj.insert("status".to_string(), json!("denied"));
            obj.insert("approved".to_string(), json!(false));
            obj.insert("deniedAt".to_string(), json!(now));
        }
        let updated = transaction
            .execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection='trust_approvals' AND id=$1 AND body->>'owner'=$2 AND body->>'status'='pending'",
                &[&id, &owner, &record, &now],
            )
            .map_err(|error| describe(&error))?;
        if updated != 1 {
            return Err("Approval request is no longer pending.".to_string());
        }
        transaction.commit().map_err(|error| describe(&error))?;
        Ok(())
    }

    pub fn consume_trust_approval_tx(
        &self,
        owner: &str,
        token: &str,
        action: &str,
        digest: &str,
        thread_id: Option<&str>,
    ) -> Result<TrustApprovalReceipt, String> {
        if owner.is_empty() || token.is_empty() || action.is_empty() || digest.is_empty() {
            return Err("Approval token is incomplete.".to_string());
        }
        let mut client = self.connect()?;
        let mut transaction = client.transaction().map_err(|error| describe(&error))?;
        let now = iso_now();
        let rows = transaction
            .query(
                "UPDATE docs
                 SET body = (body - 'token') || jsonb_build_object('status', 'executing', 'consumedAt', $5::text),
                     updated_at = $5
                 WHERE collection = 'trust_approvals'
                   AND id = (
                     SELECT id FROM docs
                     WHERE collection = 'trust_approvals'
                       AND body->>'owner' = $1
                       AND body->>'token' = $2
                       AND body->>'status' = 'approved'
                       AND lower(coalesce(body->>'action', '')) = lower($3)
                       AND body->>'digest' = $4
                       AND (body->>'expiresAt' IS NULL OR body->>'expiresAt' > $5)
                       AND ($6::text IS NULL OR body->>'threadId' = $6)
                     LIMIT 1
                     FOR UPDATE
                   )
                   AND body->>'status' = 'approved'
                 RETURNING id",
                &[&owner, &token, &action, &digest, &now, &thread_id],
            )
            .map_err(|error| describe(&error))?;
        if rows.len() != 1 {
            return Err("Approval token is invalid, expired, or already used.".to_string());
        }
        let id: String = rows[0].get(0);
        transaction.commit().map_err(|error| describe(&error))?;
        Ok(TrustApprovalReceipt {
            id,
            owner: owner.to_string(),
            url: self.url.clone(),
            schema: self.schema.clone(),
            finished: false,
        })
    }

    pub fn finish_trust_approval_tx(
        &self,
        mut receipt: TrustApprovalReceipt,
        status: &str,
    ) -> Result<(), String> {
        let mut client = self.connect()?;
        let now = iso_now();
        let updated = client
            .execute(
                "UPDATE docs SET body = body || jsonb_build_object('status', $3::text, 'finishedAt', $4::text), updated_at = $4 WHERE collection = 'trust_approvals' AND id = $1 AND body->>'owner' = $2 AND body->>'status' = 'executing'",
                &[&receipt.id, &receipt.owner, &status, &now],
            )
            .map_err(|error| describe(&error))?;
        if updated != 1 {
            return Err("Trust approval could not be finalized.".to_string());
        }
        receipt.finished = true;
        Ok(())
    }

    pub fn transition_doc_tx<F>(
        &self,
        collection: &str,
        id: &str,
        mutator: F,
    ) -> Result<Value, (u16, String)>
    where
        F: FnOnce(&Value) -> Result<Option<Value>, (u16, String)>,
    {
        let mut client = self.connect().map_err(|error| (500, error))?;
        let mut transaction = client
            .transaction()
            .map_err(|error| (500, describe(&error)))?;
        let row = transaction
            .query_opt(
                "SELECT body FROM docs WHERE collection=$1 AND id=$2 FOR UPDATE",
                &[&collection, &id],
            )
            .map_err(|error| (500, describe(&error)))?;
        let Some(row) = row else {
            return Err((404, "Record not found.".to_string()));
        };
        let current: Value = row.get(0);
        let next = match mutator(&current)? {
            Some(updated_doc) => updated_doc,
            None => return Ok(current),
        };
        let now = iso_now();
        let updated = transaction
            .execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection=$1 AND id=$2",
                &[&collection, &id, &next, &now],
            )
            .map_err(|error| (500, describe(&error)))?;
        if updated != 1 {
            return Err((409, "Concurrent update detected.".to_string()));
        }
        transaction
            .commit()
            .map_err(|error| (500, describe(&error)))?;
        Ok(next)
    }

    pub fn rewrite_json<F, B>(
        &self,
        patterns: &[&str],
        meta: (&str, &Value),
        mut rewrite: F,
        before_commit: B,
    ) -> Result<usize, String>
    where
        F: FnMut(&str, &str, &mut Value) -> Result<bool, String>,
        B: FnOnce() -> Result<(), String>,
    {
        let mut client = self.connect()?;
        let mut transaction = client.transaction().map_err(read_failure)?;
        transaction
            .batch_execute("LOCK TABLE docs, settings IN EXCLUSIVE MODE")
            .map_err(read_failure)?;
        let mut changed = 0usize;
        let rows = transaction
            .query(
                "SELECT collection, id, body FROM docs WHERE body::text LIKE ANY($1) ORDER BY seq",
                &[&patterns],
            )
            .map_err(read_failure)?;
        for row in rows {
            let collection: String = row.get(0);
            let id: String = row.get(1);
            let mut body: Value = row.get(2);
            if rewrite(&collection, &id, &mut body)? {
                transaction
                    .execute(
                        "UPDATE docs SET body=$3 WHERE collection=$1 AND id=$2",
                        &[&collection, &id, &body],
                    )
                    .map_err(read_failure)?;
                changed += 1;
            }
        }
        let rows = transaction
            .query("SELECT key, body FROM settings", &[])
            .map_err(read_failure)?;
        for row in rows {
            let key: String = row.get(0);
            let mut body: Value = row.get(1);
            if rewrite(&format!("settings/{key}"), "", &mut body)? {
                transaction
                    .execute("UPDATE settings SET body=$2 WHERE key=$1", &[&key, &body])
                    .map_err(read_failure)?;
                changed += 1;
            }
        }
        transaction
            .execute(
                "INSERT INTO settings(key,body) VALUES($1,$2)
                 ON CONFLICT(key) DO UPDATE SET body=EXCLUDED.body",
                &[&meta.0, meta.1],
            )
            .map_err(read_failure)?;
        before_commit()?;
        transaction.commit().map_err(read_failure)?;
        Ok(changed)
    }

    pub fn record_approval_progress(&self, id: &str, progress: &Value) -> Result<u64, String> {
        self.execute(
            "UPDATE docs SET body = jsonb_set(body, '{progress}', $2::jsonb), updated_at = $3 WHERE collection = 'approvals' AND id = $1 AND body->>'status' = 'executing'",
            &[&id, progress, &iso_now()],
        )
    }

    pub fn settle_interrupted_approvals(&self, before: &str) -> Result<u64, String> {
        self.execute(
            "UPDATE docs SET body = body || jsonb_build_object('status', 'uncertain'), updated_at = $2 WHERE collection IN ('approvals', 'trust_approvals') AND body->>'status' = 'executing' AND body->>'decidedAt' < $1",
            &[&before, &iso_now()],
        )
    }

    pub fn expire_approval(&self, id: &str, owner: &str) -> Result<bool, String> {
        self.execute(
            "UPDATE docs SET body = body || jsonb_build_object('status', 'expired', 'decidedAt', $3::text), updated_at = $3 WHERE collection = 'approvals' AND id = $1 AND body->>'owner' = $2 AND body->>'status' = 'pending'",
            &[&id, &owner, &iso_now()],
        )
        .map(|updated| updated == 1)
    }

    pub fn expire_pending_approvals_tx(&self, owner: &str, now: &str) -> Result<u64, String> {
        let mut client = self.connect()?;
        let mut transaction = client.transaction().map_err(|error| describe(&error))?;
        let updated = transaction
            .execute(
                "UPDATE docs SET body = body || jsonb_build_object('status', 'expired', 'decidedAt', $2::text), updated_at = $2 WHERE collection = 'approvals' AND body->>'owner' = $1 AND body->>'status' = 'pending' AND COALESCE(body->>'expiresAt', '') <> '' AND body->>'expiresAt' <= $2",
                &[&owner, &now],
            )
            .map_err(|error| describe(&error))?;
        transaction.commit().map_err(|error| describe(&error))?;
        Ok(updated)
    }

    pub fn expire_open_interactions_tx(
        &self,
        owner: &str,
        thread_id: &str,
        now: &str,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        let mut transaction = client.transaction().map_err(|error| describe(&error))?;
        let rows = transaction
            .query(
                "UPDATE docs SET body = body || jsonb_build_object('status', 'expired', 'updatedAt', $3::text), updated_at = $3 WHERE collection = 'card_interactions' AND body->>'owner' = $1 AND body->>'threadId' = $2 AND body->>'status' = 'open' AND COALESCE(body->>'validUntil', '') <> '' AND body->>'validUntil' <= $3 RETURNING body",
                &[&owner, &thread_id, &now],
            )
            .map_err(|error| describe(&error))?;
        transaction.commit().map_err(|error| describe(&error))?;
        Ok(rows.into_iter().map(|row| row.get(0)).collect())
    }

    pub fn supersede_open_interactions_tx(
        &self,
        owner: &str,
        thread_id: &str,
        except: Option<&str>,
        now: &str,
    ) -> Result<Vec<Value>, String> {
        let mut client = self.connect()?;
        let mut transaction = client.transaction().map_err(|error| describe(&error))?;
        let rows = transaction
            .query(
                "UPDATE docs SET body = body || jsonb_build_object('status', 'superseded', 'updatedAt', $4::text), updated_at = $4 WHERE collection = 'card_interactions' AND body->>'owner' = $1 AND body->>'threadId' = $2 AND body->>'status' = 'open' AND ($3::text IS NULL OR id <> $3) RETURNING body",
                &[&owner, &thread_id, &except, &now],
            )
            .map_err(|error| describe(&error))?;
        transaction.commit().map_err(|error| describe(&error))?;
        Ok(rows.into_iter().map(|row| row.get(0)).collect())
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let Some(schema) = &self.schema else {
            return;
        };
        if !owns_test_schema(schema) {
            return;
        }
        if let Ok(mut client) = self.pool.get() {
            let _ =
                client.batch_execute(&format!("DROP SCHEMA IF EXISTS {} CASCADE", quoted(schema)));
        }
    }
}

fn owns_test_schema(schema: &str) -> bool {
    let Some(rest) = schema.strip_prefix("nod_test_") else {
        return false;
    };
    !rest.is_empty()
        && rest.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        })
}

#[cfg(not(test))]
fn database_url() -> Result<String, String> {
    let url = std::env::var("DATABASE_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "DATABASE_URL must point to the Nod PostgreSQL database.".to_string())?;
    let scheme_ok = url.starts_with("postgres://") || url.starts_with("postgresql://");
    if !scheme_ok {
        return Err("DATABASE_URL must start with postgres:// or postgresql://.".to_string());
    }
    Ok(url)
}

#[cfg(test)]
fn database_url() -> Result<String, String> {
    test_database_url()
}

#[cfg(test)]
fn test_database_url() -> Result<String, String> {
    resolve_test_database_url(std::env::var("NOD_TEST_DATABASE_URL").ok())
}

#[cfg(test)]
fn resolve_test_database_url(value: Option<String>) -> Result<String, String> {
    let url = value
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            "NOD_TEST_DATABASE_URL must point to a disposable PostgreSQL test database.".to_string()
        })?;
    if !(url.starts_with("postgres://") || url.starts_with("postgresql://")) {
        return Err(
            "NOD_TEST_DATABASE_URL must start with postgres:// or postgresql://.".to_string(),
        );
    }
    Ok(url)
}

const IDLE_CONNECTIONS: u32 = 3;

fn pool_size() -> u32 {
    let default = if cfg!(test) { 4 } else { 12 };
    std::env::var("DATABASE_POOL_MAX")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|size| *size > 0)
        .unwrap_or(default)
        .min(64)
}

#[cfg(test)]
fn isolated_schema() -> String {
    let raw = uuid().replace('-', "");
    let name: String = raw
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .take(24)
        .collect();
    format!("nod_test_{name}")
}

fn quoted(identifier: &str) -> String {
    let safe: String = identifier
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '_')
        .collect();
    format!("\"{safe}\"")
}

fn describe(error: &postgres::Error) -> String {
    match error.as_db_error() {
        Some(details) => format!("{} ({})", details.message(), details.code().code()),
        None => error.to_string(),
    }
}

fn read_failure(error: postgres::Error) -> String {
    format!("The database failed: {}", describe(&error))
}

fn report<T>(operation: &str, result: Result<T, String>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("Database {operation} failed: {error}");
            None
        }
    }
}

pub fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(target), Value::Object(patch)) => {
            for (key, value) in patch {
                if value.is_null() {
                    target.remove(key);
                } else {
                    merge(target.entry(key.clone()).or_insert(Value::Null), value);
                }
            }
        }
        (target, patch) => *target = patch.clone(),
    }
}

pub fn data_directory() -> PathBuf {
    if let Ok(custom) = std::env::var("NOD_DATA_DIR")
        && !custom.trim().is_empty()
    {
        return PathBuf::from(custom);
    }
    if cfg!(test) {
        return std::env::temp_dir().join(format!("nod-test-data-{}", std::process::id()));
    }
    for variable in ["APPDATA", "LOCALAPPDATA"] {
        if let Ok(root) = std::env::var(variable)
            && !root.trim().is_empty()
        {
            return PathBuf::from(root).join("Nod");
        }
    }
    PathBuf::from("nod-data")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_database_url_requires_an_explicit_disposable_database() {
        assert!(resolve_test_database_url(None).is_err());
        assert!(resolve_test_database_url(Some("   ".to_string())).is_err());
        assert!(resolve_test_database_url(Some("sqlite://nod.db".to_string())).is_err());
        assert_eq!(
            resolve_test_database_url(Some("postgres://nod@127.0.0.1/nod_test".to_string()))
                .unwrap(),
            "postgres://nod@127.0.0.1/nod_test"
        );
    }

    #[test]
    fn teardown_only_owns_generated_test_schemas() {
        assert!(owns_test_schema("nod_test_abc123"));
        assert!(!owns_test_schema("public"));
        assert!(!owns_test_schema("nod_test_"));
        assert!(!owns_test_schema("nod_test_ABC"));
        assert!(!owns_test_schema("nod_test_abc;drop"));
    }

    #[test]
    fn legacy_artifacts_are_stamped_with_their_page_group_once_and_latest_pages_by_group() {
        let store = Store::open_in_memory().unwrap();
        let artifact = |id: &str, at: &str| json!({ "id": id, "owner": "owner", "name": format!("{id}.html"), "createdAt": at });
        store
            .put(
                "artifacts",
                "a1",
                &artifact("a1", "2026-01-01T00:00:00.000Z"),
            )
            .unwrap();
        store
            .put(
                "artifacts",
                "a2",
                &artifact("a2", "2026-01-02T00:00:00.000Z"),
            )
            .unwrap();
        store
            .put(
                "artifacts",
                "solo",
                &artifact("solo", "2026-01-03T00:00:00.000Z"),
            )
            .unwrap();
        store
            .put("pages", "page-1", &json!({ "id": "page-1", "owner": "owner", "artifactId": "a1", "revision": 1, "title": "Report" }))
            .unwrap();
        store
            .put("page_versions", "pv-2", &json!({ "id": "pv-2", "owner": "owner", "pageId": "page-1", "artifactId": "a2", "revision": 2 }))
            .unwrap();
        store
            .put("artifacts", "other", &json!({ "id": "other", "owner": "someone-else", "name": "x.html", "createdAt": "2026-01-04T00:00:00.000Z" }))
            .unwrap();
        store
            .put("pages", "page-other", &json!({ "id": "page-other", "owner": "someone-else", "artifactId": "a1", "revision": 9 }))
            .unwrap();
        store.init_schema().unwrap();
        let first = store.get("artifacts", "a1").unwrap();
        assert_eq!(first["groupId"], json!("page-1"));
        assert_eq!(first["version"], json!(1));
        assert_eq!(first["title"], json!("Report"));
        let second = store.get("artifacts", "a2").unwrap();
        assert_eq!(second["groupId"], json!("page-1"));
        assert_eq!(second["version"], json!(2));
        assert!(
            store
                .get("artifacts", "solo")
                .unwrap()
                .get("groupId")
                .is_none()
        );
        assert!(
            store
                .get("artifacts", "other")
                .unwrap()
                .get("groupId")
                .is_none()
        );
        store.init_schema().unwrap();
        assert_eq!(store.get("artifacts", "a1").unwrap(), first);

        let newest = store
            .latest_artifacts_page("owner", true, None, 10)
            .unwrap();
        let ids: Vec<&str> = newest
            .iter()
            .map(|doc| doc["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["solo", "a2"]);
        let oldest = store
            .latest_artifacts_page("owner", false, None, 1)
            .unwrap();
        assert_eq!(oldest[0]["id"], json!("a2"));
        let rest = store
            .latest_artifacts_page(
                "owner",
                false,
                Some(("2026-01-02T00:00:00.000Z", "page-1")),
                10,
            )
            .unwrap();
        assert_eq!(rest[0]["id"], json!("solo"));

        store
            .put(
                "artifacts",
                "undated",
                &json!({ "id": "undated", "owner": "owner", "name": "shot.png" }),
            )
            .unwrap();
        let ids = |newest: bool, after: Option<(&str, &str)>| -> Vec<String> {
            store
                .latest_artifacts_page("owner", newest, after, 10)
                .unwrap()
                .iter()
                .map(|doc| doc["id"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(ids(true, None), ["solo", "a2", "undated"]);
        assert_eq!(
            ids(true, Some(("2026-01-02T00:00:00.000Z", "page-1"))),
            ["undated"]
        );
        assert_eq!(ids(false, Some(("", "undated"))), ["a2", "solo"]);
    }

    #[test]
    fn put_once_claims_an_id_only_for_the_first_writer() {
        let store = Store::open_in_memory().unwrap();
        assert!(
            store
                .put_once("whatsapp-inbound", "m1", &json!({ "from": "a" }))
                .unwrap()
        );
        assert!(
            !store
                .put_once("whatsapp-inbound", "m1", &json!({ "from": "b" }))
                .unwrap()
        );
        assert_eq!(
            store.get("whatsapp-inbound", "m1").unwrap()["from"],
            json!("a")
        );
        assert_eq!(store.count("whatsapp-inbound").unwrap(), 1);
    }

    #[test]
    fn readers_and_writers_report_a_database_failure_instead_of_an_empty_value() {
        let store = Store::open_in_memory().unwrap();
        store
            .put("messages", "m1", &json!({ "threadId": "t" }))
            .unwrap();
        store
            .connect()
            .unwrap()
            .batch_execute("ALTER TABLE docs RENAME TO docs_gone")
            .unwrap();
        let failed = |result: Result<(), String>| {
            let error = result.unwrap_err();
            assert!(error.contains("The database failed"), "{error}");
            assert!(error.contains("docs"), "{error}");
        };
        failed(
            store
                .thread_window("t", (None, None), true, 5, 0)
                .map(|_| ()),
        );
        failed(store.thread_page("messages", "t", None, 5).map(|_| ()));
        failed(store.newest_messages("user", 5).map(|_| ()));
        failed(store.messages_after("user", ("", ""), 5).map(|_| ()));
        failed(store.count("messages").map(|_| ()));
        failed(store.search("messages", "t", "x", 5).map(|_| ()));
        failed(store.patch("messages", "m1", &json!({})).map(|_| ()));
        failed(store.put_once("messages", "m2", &json!({})).map(|_| ()));
        failed(
            store
                .try_matching_field("messages", "threadId", &["t".to_string()])
                .map(|_| ()),
        );
        store
            .connect()
            .unwrap()
            .batch_execute("ALTER TABLE docs_gone RENAME TO docs")
            .unwrap();
    }

    #[test]
    fn patch_merges_json_and_removes_null_keys() {
        let store = Store::open_in_memory().unwrap();
        store
            .put("bots", "b1", &json!({ "name": "Nod", "color": "blue" }))
            .unwrap();
        let patched = store
            .patch("bots", "b1", &json!({ "color": null, "effort": "high" }))
            .unwrap()
            .unwrap();
        assert_eq!(patched, json!({ "name": "Nod", "effort": "high" }));
        assert_eq!(store.get("bots", "b1").unwrap(), patched);
    }

    #[test]
    fn blobs_round_trip_bytes() {
        let store = Store::open_in_memory().unwrap();
        let id = store.put_blob(b"png-bytes").unwrap();
        assert_eq!(store.get_blob(&id).unwrap(), b"png-bytes");
        store.delete_blob(&id);
        assert!(store.get_blob(&id).is_none());
    }

    #[test]
    fn search_uses_postgres_full_text_and_keeps_owner_text_out_of_broken_rows() {
        let store = Store::open_in_memory().unwrap();
        store
            .put(
                "messages",
                "m1",
                &json!({
                    "id": "m1",
                    "threadId": "t1",
                    "text": "The deployment pipeline is running late",
                    "createdAt": "2026-01-01T00:00:00.000Z"
                }),
            )
            .unwrap();
        store
            .put(
                "messages",
                "m2",
                &json!({
                    "id": "m2",
                    "threadId": "t1",
                    "text": "Deployed the build",
                    "hiddenAt": "2026-01-02T00:00:00.000Z",
                    "createdAt": "2026-01-02T00:00:00.000Z"
                }),
            )
            .unwrap();
        let hits = store.search("messages", "t1", "deploy", 50).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0["id"], json!("m1"));
        assert!(hits[0].1.contains("deployment"));
        let snippet = store.snippet("The deployment pipeline is running late", "deploy");
        assert!(snippet.unwrap().contains("deployment"));
    }

    #[test]
    fn saving_changes_keeps_fields_another_writer_changed_meanwhile() {
        let store = Store::open_in_memory().unwrap();
        let before =
            json!({ "id": "s", "title": "Old", "activeRun": { "turnId": "t" }, "note": 1 });
        store.put("schedules", "s", &before).unwrap();
        store
            .put(
                "schedules",
                "s",
                &json!({ "id": "s", "title": "Old", "activeRun": null, "note": 1 }),
            )
            .unwrap();
        let mut after = before.clone();
        after["title"] = json!("New");
        after.as_object_mut().unwrap().remove("note");
        store
            .save_changes("schedules", "s", &before, &after)
            .unwrap();
        assert_eq!(
            store.get("schedules", "s").unwrap(),
            json!({ "id": "s", "title": "New", "activeRun": null })
        );
        store.delete("schedules", "s");
        let gone = store.save_changes("schedules", "s", &before, &after);
        assert!(gone.unwrap_err().contains("no longer there"));
        assert!(store.get("schedules", "s").is_none());
    }

    #[test]
    fn an_approval_left_executing_by_a_crash_becomes_uncertain_after_restart() {
        let store = Store::open_in_memory().unwrap();
        for (id, status, at) in [
            ("crashed", "executing", "2026-01-01T00:00:00.000Z"),
            ("current", "executing", "2026-01-03T00:00:00.000Z"),
            ("waiting", "pending", "2026-01-01T00:00:00.000Z"),
        ] {
            store
                .put(
                    "approvals",
                    id,
                    &json!({ "id": id, "status": status, "decidedAt": at }),
                )
                .unwrap();
        }
        let settled = store.settle_interrupted_approvals("2026-01-02T00:00:00.000Z");
        assert_eq!(settled, Ok(1));
        let status = |id: &str| store.get("approvals", id).unwrap()["status"].clone();
        assert_eq!(status("crashed"), json!("uncertain"));
        assert_eq!(status("current"), json!("executing"));
        assert_eq!(status("waiting"), json!("pending"));
    }
}
