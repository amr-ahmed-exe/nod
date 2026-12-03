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
}

pub struct TurnLease {
    client: postgres::Client,
    key: i64,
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
            Self::build(directory, Some(isolated_schema()))
        }
        #[cfg(not(test))]
        {
            Self::build(directory, None)
        }
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, String> {
        Self::build(std::env::temp_dir(), Some(isolated_schema()))
    }

    fn build(directory: PathBuf, schema: Option<String>) -> Result<Self, String> {
        let url = database_url()?;
        if schema.is_some() {
            #[cfg(test)]
            prepare_test_database(&url)?;
        }
        let mut config: postgres::Config = url
            .parse()
            .map_err(|_| "DATABASE_URL is not a valid PostgreSQL connection string.".to_string())?;
        config.application_name("nod");
        config.connect_timeout(Duration::from_secs(10));
        if let Some(schema) = &schema {
            config.options(&format!("-c search_path={}", quoted(schema)));
        }
        let manager = PostgresConnectionManager::new(config, NoTls);
        let pool = Pool::builder()
            .max_size(pool_size())
            .connection_timeout(Duration::from_secs(10))
            .build(manager)
            .map_err(|error| format!("Could not open the database pool: {error}"))?;
        let store = Self {
            pool,
            directory,
            schema,
            url: url.clone(),
        };
        store.init_schema()?;
        Ok(store)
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
                 CREATE INDEX IF NOT EXISTS docs_messages_text_search
                    ON docs USING gin (to_tsvector('english',coalesce(body->>'text','')))
                    WHERE collection='messages';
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

    pub fn put_once(&self, collection: &str, id: &str, body: &Value) -> bool {
        let updated = iso_now();
        self.execute(
            "INSERT INTO docs(collection,id,body,updated_at) VALUES($1,$2,$3,$4)
             ON CONFLICT(collection,id) DO NOTHING",
            &[&collection, &id, body, &updated],
        )
        .map(|changed| changed > 0)
        .unwrap_or(false)
    }

    pub fn get(&self, collection: &str, id: &str) -> Option<Value> {
        let mut client = self.connect().ok()?;
        client
            .query_opt(
                "SELECT body FROM docs WHERE collection=$1 AND id=$2",
                &[&collection, &id],
            )
            .ok()
            .flatten()
            .map(|row| row.get(0))
    }

    pub fn exists(&self, collection: &str, id: &str) -> bool {
        self.get(collection, id).is_some()
    }

    pub fn pairs(&self, collection: &str) -> Vec<(String, Value)> {
        let Ok(mut client) = self.connect() else {
            return Vec::new();
        };
        match client.query(
            "SELECT id, body FROM docs WHERE collection=$1 ORDER BY seq",
            &[&collection],
        ) {
            Ok(rows) => rows
                .into_iter()
                .map(|row| (row.get(0), row.get(1)))
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn all(&self, collection: &str) -> Vec<Value> {
        self.pairs(collection)
            .into_iter()
            .map(|(_, value)| value)
            .collect()
    }

    pub fn delete(&self, collection: &str, id: &str) -> bool {
        self.execute(
            "DELETE FROM docs WHERE collection=$1 AND id=$2",
            &[&collection, &id],
        )
        .map(|count| count > 0)
        .unwrap_or(false)
    }

    pub fn clear(&self, collection: &str) {
        let _ = self.execute("DELETE FROM docs WHERE collection=$1", &[&collection]);
    }

    pub fn patch(&self, collection: &str, id: &str, patch: &Value) -> Option<Value> {
        let mut client = self.connect().ok()?;
        let mut transaction = client.transaction().ok()?;
        let row = transaction
            .query_opt(
                "SELECT body FROM docs WHERE collection=$1 AND id=$2 FOR UPDATE",
                &[&collection, &id],
            )
            .ok()
            .flatten()?;
        let mut current: Value = row.get(0);
        merge(&mut current, patch);
        let updated = iso_now();
        transaction
            .execute(
                "UPDATE docs SET body=$3, updated_at=$4 WHERE collection=$1 AND id=$2",
                &[&collection, &id, &current, &updated],
            )
            .ok()?;
        transaction.commit().ok()?;
        Some(current)
    }

    pub fn count(&self, collection: &str) -> usize {
        let Ok(mut client) = self.connect() else {
            return 0;
        };
        client
            .query_one(
                "SELECT COUNT(*) FROM docs WHERE collection=$1",
                &[&collection],
            )
            .ok()
            .map(|row| row.get::<_, i64>(0).max(0) as usize)
            .unwrap_or(0)
    }

    pub fn search(
        &self,
        collection: &str,
        thread: &str,
        query: &str,
        limit: usize,
    ) -> Vec<(Value, String)> {
        let Ok(mut client) = self.connect() else {
            return Vec::new();
        };
        let limit = i64::try_from(limit).unwrap_or(50);
        match client.query(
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
        ) {
            Ok(rows) => rows
                .into_iter()
                .map(|row| (row.get(0), row.get(1)))
                .collect(),
            Err(_) => Vec::new(),
        }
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

    pub fn setting(&self, key: &str) -> Option<Value> {
        let mut client = self.connect().ok()?;
        client
            .query_opt("SELECT body FROM settings WHERE key=$1", &[&key])
            .ok()
            .flatten()
            .map(|row| row.get(0))
    }

    pub fn set_setting(&self, key: &str, value: &Value) {
        let _ = self.execute(
            "INSERT INTO settings(key,body) VALUES($1,$2)
             ON CONFLICT(key) DO UPDATE SET body=EXCLUDED.body",
            &[&key, value],
        );
    }

    pub fn compact(&self) {
        if let Ok(mut client) = self.connect() {
            let _ = client.batch_execute("VACUUM (ANALYZE)");
        }
    }

    pub fn update_setting(&self, key: &str, patch: &Value) -> Value {
        let mut current = self.setting(key).unwrap_or_else(|| json!({}));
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

    pub fn get_blob(&self, id: &str) -> Option<Vec<u8>> {
        let mut client = self.connect().ok()?;
        client
            .query_opt("SELECT body FROM blobs WHERE id=$1", &[&id])
            .ok()
            .flatten()
            .map(|row| row.get(0))
    }

    #[allow(dead_code)]
    pub fn delete_blob(&self, id: &str) {
        let _ = self.execute("DELETE FROM blobs WHERE id=$1", &[&id]);
    }

    pub fn document_path(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }

    pub fn lock_turn(&self, key: &str) -> Result<TurnLease, String> {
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
        let mut client = postgres::Client::connect(&self.url, NoTls)
            .map_err(|error| format!("The database is unavailable: {}", describe(&error)))?;
        client
            .query_one("SELECT pg_advisory_lock($1)", &[&advisory])
            .map_err(|error| format!("Could not lock the conversation: {}", describe(&error)))?;
        Ok(TurnLease {
            client,
            key: advisory,
        })
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let Some(schema) = &self.schema else {
            return;
        };
        if let Ok(mut client) = self.pool.get() {
            let _ =
                client.batch_execute(&format!("DROP SCHEMA IF EXISTS {} CASCADE", quoted(schema)));
        }
    }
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
    Ok(test_database_url())
}

#[cfg(test)]
fn test_database_url() -> String {
    std::env::var("NOD_TEST_DATABASE_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::var("DATABASE_URL")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| "postgres://postgres@127.0.0.1:5432/postgres".to_string())
}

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
fn prepare_test_database(url: &str) -> Result<(), String> {
    use std::sync::OnceLock;
    static READY: OnceLock<Result<(), String>> = OnceLock::new();
    READY
        .get_or_init(|| {
            let mut client = postgres::Client::connect(url, NoTls).map_err(|error| {
                format!("Could not reach the test database: {}", describe(&error))
            })?;
            client
                .batch_execute("SELECT pg_advisory_lock(727274001)")
                .map_err(|error| {
                    format!("Could not lock the test database: {}", describe(&error))
                })?;
            let rows = client
                .query(
                    "SELECT nspname FROM pg_namespace WHERE left(nspname,9)='nod_test_'",
                    &[],
                )
                .map_err(|error| {
                    format!("Could not list the test schemas: {}", describe(&error))
                })?;
            for row in rows {
                let name: String = row.get(0);
                client
                    .batch_execute(&format!("DROP SCHEMA IF EXISTS {} CASCADE", quoted(&name)))
                    .map_err(|error| {
                        format!("Could not drop a test schema: {}", describe(&error))
                    })?;
            }
            std::mem::forget(client);
            Ok(())
        })
        .clone()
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
    fn put_once_claims_an_id_only_for_the_first_writer() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.put_once("whatsapp-inbound", "m1", &json!({ "from": "a" })));
        assert!(!store.put_once("whatsapp-inbound", "m1", &json!({ "from": "b" })));
        assert_eq!(
            store.get("whatsapp-inbound", "m1").unwrap()["from"],
            json!("a")
        );
        assert_eq!(store.count("whatsapp-inbound"), 1);
    }

    #[test]
    fn patch_merges_json_and_removes_null_keys() {
        let store = Store::open_in_memory().unwrap();
        store
            .put("bots", "b1", &json!({ "name": "Nod", "color": "blue" }))
            .unwrap();
        let patched = store
            .patch("bots", "b1", &json!({ "color": null, "effort": "high" }))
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
        let hits = store.search("messages", "t1", "deploy", 50);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0["id"], json!("m1"));
        assert!(hits[0].1.contains("deployment"));
        let snippet = store.snippet("The deployment pipeline is running late", "deploy");
        assert!(snippet.unwrap().contains("deployment"));
    }
}
