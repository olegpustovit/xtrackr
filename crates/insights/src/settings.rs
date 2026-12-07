//! Per-workspace IP retention.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use sqlx::PgPool;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(i16)]
pub enum IpMode {
    Off = 0,
    // Privacy-preserving default; owners opt in to full addresses.
    #[default]
    Truncated = 1,
    Full = 2,
}

pub async fn get(pool: &PgPool, tenant_id: i64) -> Result<IpMode, sqlx::Error> {
    let mode = sqlx::query_scalar!(
        "SELECT ip_mode FROM insights_settings WHERE tenant_id = $1",
        tenant_id
    )
    .fetch_optional(pool)
    .await?;
    Ok(match mode {
        Some(2) => IpMode::Full,
        None | Some(1) => IpMode::Truncated,
        Some(_) => IpMode::Off,
    })
}

pub async fn set(pool: &PgPool, tenant_id: i64, mode: IpMode) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO insights_settings (tenant_id, ip_mode) VALUES ($1, $2)
        ON CONFLICT (tenant_id) DO UPDATE SET ip_mode = EXCLUDED.ip_mode",
        tenant_id,
        mode as i16
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub fn truncate(ip: IpAddr, mode: IpMode) -> Option<IpAddr> {
    match (mode, ip) {
        (IpMode::Off, _) => None,
        (IpMode::Full, ip) => Some(ip),
        (IpMode::Truncated, IpAddr::V4(ip)) => {
            let [a, b, c, _] = ip.octets();
            Some(Ipv4Addr::new(a, b, c, 0).into())
        }
        (IpMode::Truncated, IpAddr::V6(ip)) => {
            if let Some(ip) = ip.to_ipv4_mapped() {
                return truncate(ip.into(), mode);
            }
            let [a, b, c, ..] = ip.segments();
            Some(Ipv6Addr::new(a, b, c, 0, 0, 0, 0, 0).into())
        }
    }
}
