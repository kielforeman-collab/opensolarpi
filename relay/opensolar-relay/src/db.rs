use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use opensolar_core::SiteRole;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserRecord {
    pub id: String,
    pub email: String,
    pub password_hash: String,
    pub totp_secret: Option<String>,
    pub totp_enabled: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyRecord {
    pub id: String,
    pub user_id: String,
    pub label: String,
    pub credential_id: String,
    pub public_key_b64: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteRecord {
    pub site_id: String,
    pub site_name: String,
    pub device_public_key: String,
    pub claim_code: String,
    pub claimed: bool,
    pub lan_hint: Option<String>,
    pub pi_ssh_enabled: bool,
    pub version: String,
    pub last_seen_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteMemberRecord {
    pub site_id: String,
    pub user_id: String,
    pub email: String,
    pub role: SiteRole,
    pub ssh_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushSubscriptionRecord {
    pub id: String,
    pub user_id: String,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub label: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayAlertRecord {
    pub id: i64,
    pub timestamp: String,
    pub site_id: String,
    pub severity: String,
    pub title: String,
    pub message: String,
}

/// Zero-telemetry-storage metadata database for the OpenSolarPi Relay Server.
/// Persists ONLY accounts, passkeys, site metadata, RBAC, push subscriptions, and offline heartbeat alerts.
pub struct RelayDb {
    conn: Mutex<Connection>,
}

impl RelayDb {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)
            .with_context(|| format!("Failed opening Relay DB at {}", path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;

             CREATE TABLE IF NOT EXISTS users (
                 id TEXT PRIMARY KEY,
                 email TEXT UNIQUE NOT NULL,
                 password_hash TEXT NOT NULL,
                 totp_secret TEXT,
                 totp_enabled INTEGER NOT NULL DEFAULT 0,
                 created_at TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS passkeys (
                 id TEXT PRIMARY KEY,
                 user_id TEXT NOT NULL,
                 label TEXT NOT NULL,
                 credential_id TEXT UNIQUE NOT NULL,
                 public_key_b64 TEXT NOT NULL,
                 created_at TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS sites (
                 site_id TEXT PRIMARY KEY,
                 site_name TEXT NOT NULL,
                 device_public_key TEXT UNIQUE NOT NULL,
                 claim_code TEXT NOT NULL,
                 claimed INTEGER NOT NULL DEFAULT 0,
                 lan_hint TEXT,
                 pi_ssh_enabled INTEGER NOT NULL DEFAULT 0,
                 version TEXT NOT NULL DEFAULT '0.1.0',
                 last_seen_at TEXT
             );

             CREATE TABLE IF NOT EXISTS site_members (
                 site_id TEXT NOT NULL,
                 user_id TEXT NOT NULL,
                 role TEXT NOT NULL,
                 ssh_enabled INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (site_id, user_id)
             );

             CREATE TABLE IF NOT EXISTS push_subscriptions (
                 id TEXT PRIMARY KEY,
                 user_id TEXT NOT NULL,
                 endpoint TEXT UNIQUE NOT NULL,
                 p256dh TEXT NOT NULL,
                 auth TEXT NOT NULL,
                 label TEXT,
                 created_at TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS relay_alerts (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 timestamp TEXT NOT NULL,
                 site_id TEXT NOT NULL,
                 severity TEXT NOT NULL,
                 title TEXT NOT NULL,
                 message TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS revoked_jtis (
                 jti TEXT PRIMARY KEY,
                 exp INTEGER NOT NULL
             );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn revoke_jti(&self, jti: &str, exp: i64) -> Result<()> {
        let now_ts = Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute("DELETE FROM revoked_jtis WHERE exp <= ?1", params![now_ts]);
        conn.execute(
            "INSERT OR REPLACE INTO revoked_jtis (jti, exp) VALUES (?1, ?2)",
            params![jti, exp],
        )?;
        Ok(())
    }

    pub fn load_active_revoked_jtis(
        &self,
        now_ts: i64,
    ) -> Result<std::collections::HashMap<String, i64>> {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute("DELETE FROM revoked_jtis WHERE exp <= ?1", params![now_ts]);
        let mut stmt = conn.prepare("SELECT jti, exp FROM revoked_jtis WHERE exp > ?1")?;
        let mut rows = stmt.query(params![now_ts])?;
        let mut out = std::collections::HashMap::new();
        while let Some(r) = rows.next()? {
            out.insert(r.get::<_, String>(0)?, r.get::<_, i64>(1)?);
        }
        Ok(out)
    }

    pub fn create_user(&self, email: &str, password_hash: &str) -> Result<UserRecord> {
        let conn = self.conn.lock().unwrap();
        let rec = UserRecord {
            id: Uuid::new_v4().to_string(),
            email: email.trim().to_ascii_lowercase(),
            password_hash: password_hash.to_string(),
            totp_secret: None,
            totp_enabled: false,
            created_at: Utc::now().to_rfc3339(),
        };
        conn.execute(
            "INSERT INTO users (id, email, password_hash, totp_enabled, created_at) VALUES (?1,?2,?3,0,?4)",
            params![rec.id, rec.email, rec.password_hash, rec.created_at],
        )
        .context("Email already registered")?;
        Ok(rec)
    }

    pub fn find_user_by_email(&self, email: &str) -> Result<Option<UserRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, email, password_hash, totp_secret, totp_enabled, created_at FROM users WHERE email = ?1",
        )?;
        let mut rows = stmt.query(params![email.trim().to_ascii_lowercase()])?;
        if let Some(r) = rows.next()? {
            return Ok(Some(UserRecord {
                id: r.get(0)?,
                email: r.get(1)?,
                password_hash: r.get(2)?,
                totp_secret: r.get(3)?,
                totp_enabled: r.get::<_, i64>(4)? != 0,
                created_at: r.get(5)?,
            }));
        }
        Ok(None)
    }

    pub fn find_user_by_id(&self, id: &str) -> Result<Option<UserRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, email, password_hash, totp_secret, totp_enabled, created_at FROM users WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![id])?;
        if let Some(r) = rows.next()? {
            return Ok(Some(UserRecord {
                id: r.get(0)?,
                email: r.get(1)?,
                password_hash: r.get(2)?,
                totp_secret: r.get(3)?,
                totp_enabled: r.get::<_, i64>(4)? != 0,
                created_at: r.get(5)?,
            }));
        }
        Ok(None)
    }

    pub fn set_totp_secret(&self, user_id: &str, secret: Option<&str>, enabled: bool) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE users SET totp_secret = ?1, totp_enabled = ?2 WHERE id = ?3",
            params![secret, if enabled { 1 } else { 0 }, user_id],
        )?;
        Ok(())
    }

    pub fn register_passkey(
        &self,
        user_id: &str,
        label: &str,
        credential_id: &str,
        public_key_b64: &str,
    ) -> Result<PasskeyRecord> {
        let conn = self.conn.lock().unwrap();
        let rec = PasskeyRecord {
            id: Uuid::new_v4().to_string(),
            user_id: user_id.to_string(),
            label: label.to_string(),
            credential_id: credential_id.to_string(),
            public_key_b64: public_key_b64.to_string(),
            created_at: Utc::now().to_rfc3339(),
        };
        conn.execute(
            "INSERT INTO passkeys (id, user_id, label, credential_id, public_key_b64, created_at)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                rec.id,
                rec.user_id,
                rec.label,
                rec.credential_id,
                rec.public_key_b64,
                rec.created_at
            ],
        )?;
        Ok(rec)
    }

    pub fn list_passkeys(&self, user_id: &str) -> Result<Vec<PasskeyRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, user_id, label, credential_id, public_key_b64, created_at
             FROM passkeys WHERE user_id = ?1 ORDER BY created_at DESC",
        )?;
        let mut rows = stmt.query(params![user_id])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(PasskeyRecord {
                id: r.get(0)?,
                user_id: r.get(1)?,
                label: r.get(2)?,
                credential_id: r.get(3)?,
                public_key_b64: r.get(4)?,
                created_at: r.get(5)?,
            });
        }
        Ok(out)
    }

    /// Upsert a Pi device identified by its cryptographic Ed25519 public key.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_device(
        &self,
        requested_site_id: &str,
        site_name: &str,
        device_public_key: &str,
        claim_code: &str,
        lan_hint: Option<&str>,
        pi_ssh_enabled: bool,
        version: &str,
    ) -> Result<SiteRecord> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();

        // Check if this Ed25519 device key already exists
        let existing: Option<(String, bool)> = {
            let mut stmt = conn.prepare(
                "SELECT site_id, claimed FROM sites WHERE device_public_key = ?1",
            )?;
            let mut rows = stmt.query(params![device_public_key])?;
            if let Some(r) = rows.next()? {
                Some((r.get(0)?, r.get::<_, i64>(1)? != 0))
            } else {
                None
            }
        };

        if let Some((site_id, claimed)) = existing {
            conn.execute(
                "UPDATE sites
                 SET site_name = ?1, claim_code = ?2, lan_hint = ?3, pi_ssh_enabled = ?4, version = ?5, last_seen_at = ?6
                 WHERE site_id = ?7",
                params![
                    site_name,
                    claim_code,
                    lan_hint,
                    if pi_ssh_enabled { 1 } else { 0 },
                    version,
                    now,
                    site_id
                ],
            )?;
            return Ok(SiteRecord {
                site_id,
                site_name: site_name.to_string(),
                device_public_key: device_public_key.to_string(),
                claim_code: claim_code.to_string(),
                claimed,
                lan_hint: lan_hint.map(String::from),
                pi_ssh_enabled,
                version: version.to_string(),
                last_seen_at: Some(now),
            });
        }

        // Ensure unique site_id if two different Pis happen to share default "home-solar"
        let mut final_site_id = requested_site_id.trim().to_string();
        if final_site_id.is_empty() {
            final_site_id = format!("site-{}", &Uuid::new_v4().to_string()[..6]);
        }
        let collision: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sites WHERE site_id = ?1",
            params![final_site_id],
            |r| r.get(0),
        )?;
        if collision > 0 {
            final_site_id = format!("{}-{}", final_site_id, &Uuid::new_v4().to_string()[..4]);
        }

        conn.execute(
            "INSERT INTO sites
             (site_id, site_name, device_public_key, claim_code, claimed, lan_hint, pi_ssh_enabled, version, last_seen_at)
             VALUES (?1,?2,?3,?4,0,?5,?6,?7,?8)",
            params![
                final_site_id,
                site_name,
                device_public_key,
                claim_code,
                lan_hint,
                if pi_ssh_enabled { 1 } else { 0 },
                version,
                now
            ],
        )?;

        Ok(SiteRecord {
            site_id: final_site_id,
            site_name: site_name.to_string(),
            device_public_key: device_public_key.to_string(),
            claim_code: claim_code.to_string(),
            claimed: false,
            lan_hint: lan_hint.map(String::from),
            pi_ssh_enabled,
            version: version.to_string(),
            last_seen_at: Some(now),
        })
    }

    pub fn touch_site_seen(&self, site_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sites SET last_seen_at = ?1 WHERE site_id = ?2",
            params![Utc::now().to_rfc3339(), site_id],
        )?;
        Ok(())
    }

    /// Claim an unclaimed Pi using its claim code and assign the user as `Owner`.
    pub fn claim_site_by_code_for_site(
        &self,
        claim_code: &str,
        target_site_id: Option<&str>,
        user_id: &str,
        custom_name: Option<&str>,
    ) -> Result<SiteRecord> {
        let conn = self.conn.lock().unwrap();
        let code = claim_code.trim().to_ascii_uppercase();
        let mut stmt = conn.prepare(
            "SELECT site_id, site_name, device_public_key, claim_code, claimed, lan_hint, pi_ssh_enabled, version, last_seen_at
             FROM sites WHERE UPPER(claim_code) = ?1",
        )?;
        let mut rows = stmt.query(params![code])?;
        let Some(r) = rows.next()? else {
            return Err(anyhow!("Invalid claim code"));
        };
        let mut site = SiteRecord {
            site_id: r.get(0)?,
            site_name: r.get(1)?,
            device_public_key: r.get(2)?,
            claim_code: r.get(3)?,
            claimed: r.get::<_, i64>(4)? != 0,
            lan_hint: r.get(5)?,
            pi_ssh_enabled: r.get::<_, i64>(6)? != 0,
            version: r.get(7)?,
            last_seen_at: r.get(8)?,
        };
        drop(rows);
        drop(stmt);

        if let Some(expected_sid) = target_site_id.filter(|s| !s.trim().is_empty()) {
            if site.site_id != expected_sid.trim() {
                return Err(anyhow!("Claim code does not match target site"));
            }
        }

        if site.claimed {
            // Check if this user is already a member
            let already_member: i64 = conn.query_row(
                "SELECT COUNT(*) FROM site_members WHERE site_id = ?1 AND user_id = ?2",
                params![site.site_id, user_id],
                |r| r.get(0),
            )?;
            if already_member == 0 {
                return Err(anyhow!("Site '{}' is already claimed by another owner", site.site_id));
            }
            return Ok(site);
        }

        if let Some(n) = custom_name.filter(|s| !s.trim().is_empty()) {
            site.site_name = n.trim().to_string();
        }
        site.claimed = true;

        conn.execute(
            "UPDATE sites SET claimed = 1, site_name = ?1 WHERE site_id = ?2",
            params![site.site_name, site.site_id],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO site_members (site_id, user_id, role, ssh_enabled)
             VALUES (?1, ?2, 'owner', 1)",
            params![site.site_id, user_id],
        )?;
        Ok(site)
    }

    /// Rotates the claim code for ONLY the specified unclaimed `site_id` (invoked after repeated
    /// failed claim attempts targeting that site, without disturbing other unclaimed sites).
    pub fn rotate_site_claim_code(&self, site_id: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let new_code = opensolar_tunnel::generate_claim_code();
        let updated = conn.execute(
            "UPDATE sites SET claim_code = ?1 WHERE site_id = ?2 AND claimed = 0",
            params![new_code, site_id],
        )?;
        Ok(updated > 0)
    }

    pub fn list_user_sites(&self, user_id: &str) -> Result<Vec<(SiteRecord, SiteRole, bool)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT s.site_id, s.site_name, s.device_public_key, s.claim_code, s.claimed,
                    s.lan_hint, s.pi_ssh_enabled, s.version, s.last_seen_at,
                    m.role, m.ssh_enabled
             FROM sites s
             JOIN site_members m ON m.site_id = s.site_id
             WHERE m.user_id = ?1
             ORDER BY s.site_name ASC",
        )?;
        let mut rows = stmt.query(params![user_id])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let role_str: String = r.get(9)?;
            let role = SiteRole::parse_role(&role_str).unwrap_or(SiteRole::Viewer);
            let member_ssh = r.get::<_, i64>(10)? != 0;
            out.push((
                SiteRecord {
                    site_id: r.get(0)?,
                    site_name: r.get(1)?,
                    device_public_key: r.get(2)?,
                    claim_code: r.get(3)?,
                    claimed: r.get::<_, i64>(4)? != 0,
                    lan_hint: r.get(5)?,
                    pi_ssh_enabled: r.get::<_, i64>(6)? != 0,
                    version: r.get(7)?,
                    last_seen_at: r.get(8)?,
                },
                role,
                member_ssh,
            ));
        }
        Ok(out)
    }

    pub fn get_membership(&self, site_id: &str, user_id: &str) -> Result<Option<(SiteRole, bool)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT role, ssh_enabled FROM site_members WHERE site_id = ?1 AND user_id = ?2",
        )?;
        let mut rows = stmt.query(params![site_id, user_id])?;
        if let Some(r) = rows.next()? {
            let role_str: String = r.get(0)?;
            let role = SiteRole::parse_role(&role_str).unwrap_or(SiteRole::Viewer);
            let ssh = r.get::<_, i64>(1)? != 0;
            return Ok(Some((role, ssh)));
        }
        Ok(None)
    }

    pub fn get_site(&self, site_id: &str) -> Result<Option<SiteRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT site_id, site_name, device_public_key, claim_code, claimed,
                    lan_hint, pi_ssh_enabled, version, last_seen_at
             FROM sites WHERE site_id = ?1",
        )?;
        let mut rows = stmt.query(params![site_id])?;
        if let Some(r) = rows.next()? {
            return Ok(Some(SiteRecord {
                site_id: r.get(0)?,
                site_name: r.get(1)?,
                device_public_key: r.get(2)?,
                claim_code: r.get(3)?,
                claimed: r.get::<_, i64>(4)? != 0,
                lan_hint: r.get(5)?,
                pi_ssh_enabled: r.get::<_, i64>(6)? != 0,
                version: r.get(7)?,
                last_seen_at: r.get(8)?,
            }));
        }
        Ok(None)
    }

    pub fn list_site_members(&self, site_id: &str) -> Result<Vec<SiteMemberRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT m.site_id, m.user_id, u.email, m.role, m.ssh_enabled
             FROM site_members m
             JOIN users u ON u.id = m.user_id
             WHERE m.site_id = ?1
             ORDER BY u.email ASC",
        )?;
        let mut rows = stmt.query(params![site_id])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let role_str: String = r.get(3)?;
            out.push(SiteMemberRecord {
                site_id: r.get(0)?,
                user_id: r.get(1)?,
                email: r.get(2)?,
                role: SiteRole::parse_role(&role_str).unwrap_or(SiteRole::Viewer),
                ssh_enabled: r.get::<_, i64>(4)? != 0,
            });
        }
        Ok(out)
    }

    pub fn upsert_site_member(
        &self,
        site_id: &str,
        target_user_id: &str,
        role: SiteRole,
        ssh_enabled: bool,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO site_members (site_id, user_id, role, ssh_enabled)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(site_id, user_id) DO UPDATE SET
               role = excluded.role,
               ssh_enabled = excluded.ssh_enabled",
            params![site_id, target_user_id, role.as_str(), if ssh_enabled { 1 } else { 0 }],
        )?;
        Ok(())
    }

    pub fn remove_site_member(&self, site_id: &str, target_user_id: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "DELETE FROM site_members WHERE site_id = ?1 AND user_id = ?2",
            params![site_id, target_user_id],
        )?;
        Ok(affected > 0)
    }

    pub fn upsert_push_subscription(
        &self,
        user_id: &str,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
        label: Option<&str>,
    ) -> Result<PushSubscriptionRecord> {
        let conn = self.conn.lock().unwrap();
        let rec = PushSubscriptionRecord {
            id: Uuid::new_v4().to_string(),
            user_id: user_id.to_string(),
            endpoint: endpoint.to_string(),
            p256dh: p256dh.to_string(),
            auth: auth.to_string(),
            label: label.map(String::from),
            created_at: Utc::now().to_rfc3339(),
        };
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, endpoint, p256dh, auth, label, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(endpoint) DO UPDATE SET
               user_id = excluded.user_id,
               p256dh = excluded.p256dh,
               auth = excluded.auth,
               label = excluded.label",
            params![
                rec.id,
                rec.user_id,
                rec.endpoint,
                rec.p256dh,
                rec.auth,
                rec.label,
                rec.created_at
            ],
        )?;
        Ok(rec)
    }

    pub fn list_push_subscriptions(&self, user_id: &str) -> Result<Vec<PushSubscriptionRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, user_id, endpoint, p256dh, auth, label, created_at
             FROM push_subscriptions WHERE user_id = ?1 ORDER BY created_at DESC",
        )?;
        let mut rows = stmt.query(params![user_id])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(PushSubscriptionRecord {
                id: r.get(0)?,
                user_id: r.get(1)?,
                endpoint: r.get(2)?,
                p256dh: r.get(3)?,
                auth: r.get(4)?,
                label: r.get(5)?,
                created_at: r.get(6)?,
            });
        }
        Ok(out)
    }

    pub fn record_relay_alert(
        &self,
        site_id: &str,
        severity: &str,
        title: &str,
        message: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO relay_alerts (timestamp, site_id, severity, title, message)
             VALUES (?1,?2,?3,?4,?5)",
            params![Utc::now().to_rfc3339(), site_id, severity, title, message],
        )?;
        Ok(())
    }

    pub fn recent_alerts_for_user(&self, user_id: &str, limit: usize) -> Result<Vec<RelayAlertRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT a.id, a.timestamp, a.site_id, a.severity, a.title, a.message
             FROM relay_alerts a
             JOIN site_members m ON m.site_id = a.site_id
             WHERE m.user_id = ?1
             ORDER BY a.id DESC
             LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![user_id, limit as i64])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(RelayAlertRecord {
                id: r.get(0)?,
                timestamp: r.get(1)?,
                site_id: r.get(2)?,
                severity: r.get(3)?,
                title: r.get(4)?,
                message: r.get(5)?,
            });
        }
        Ok(out)
    }
}
