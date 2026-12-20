//! Notifications: a per-user inbox for app events worth surfacing
//! outside the page where they happened (Travis's bell-with-a-badge,
//! 2026-12-19). V1 events are club membership only; see clubs.rs for
//! the event matrix. Deliberately NOT notified: share-logbook
//! toggles — who shares is club-internal information, and a
//! notification would broadcast a privacy choice.
//!
//! Rules:
//! - Recipient isolation is absolute: every query is scoped by the
//!   caller's `sub`; another user's notification id is a 404, same
//!   no-leak rule as personal log entries.
//! - Personal-layer role required (auth middleware classifies
//!   /api/notifications as Personal; anonymous is 401 in Janus mode).
//! - Standalone mode: the inbox is empty and the bell is hidden —
//!   a single local user has nobody to notify them. Reads answer an
//!   empty list / zero count rather than an error, so shared UI code
//!   needs no special case beyond hiding the bell.
//! - link_url is an internal path, validated at insert; a
//!   notification must never become an open-redirect vector.
//! - Actor name + title/body are snapshots (migration 015): the
//!   notice stays readable after renames and club deletion.

use crate::auth::{AuthState, CurrentUser};
use crate::{ApiError, ApiResult};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;
use crate::db::Pool;
use sqlx::FromRow;

#[derive(Debug, Clone, FromRow)]
struct NotificationRow {
    id: i64,
    kind: String,
    title: String,
    body: String,
    link_url: String,
    actor_sub: Option<String>,
    actor_name: String,
    club_id: Option<i64>,
    read_at: Option<i64>,
    created_at: i64,
}

const COLUMNS: &str = "id, kind, title, body, link_url, actor_sub, \
    actor_name, club_id, read_at, created_at";

fn notification_json(n: &NotificationRow) -> serde_json::Value {
    serde_json::json!({
        "id": n.id,
        "kind": n.kind,
        "title": n.title,
        "body": n.body,
        "link_url": n.link_url,
        "actor_sub": n.actor_sub,
        "actor_name": n.actor_name,
        "club_id": n.club_id,
        "read_at": n.read_at,
        "created_at": n.created_at,
    })
}

pub fn actor_name(user: &CurrentUser) -> String {
    if user.display_name.trim().is_empty() {
        user.username.clone()
    } else {
        user.display_name.clone()
    }
}

/// Internal paths only: "/clubs/ve3" yes; "//evil.example",
/// "https://…", and backslash tricks no.
fn safe_link(link: &str) -> &str {
    let link = link.trim();
    if link.starts_with('/')
        && !link.starts_with("//")
        && !link.contains('\\')
        && !link.chars().any(char::is_control)
    {
        link
    } else {
        "/"
    }
}

/// Insert one notification. Self-notification is skipped (the actor
/// just did the thing; their own badge should not light up), as is
/// an empty recipient.
#[allow(clippy::too_many_arguments)]
pub async fn notify(
    pool: &Pool,
    recipient_sub: &str,
    actor: &CurrentUser,
    kind: &str,
    title: &str,
    body: &str,
    link_url: &str,
    club_id: Option<i64>,
) -> ApiResult<()> {
    if recipient_sub.is_empty() || recipient_sub == actor.sub {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO notifications (user_sub, kind, title, body, link_url, \
         actor_sub, actor_name, club_id, read_at, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NULL, $9)",
    )
    .bind(recipient_sub)
    .bind(kind)
    .bind(title)
    .bind(body)
    .bind(safe_link(link_url))
    .bind(&actor.sub)
    .bind(actor_name(actor))
    .bind(club_id)
    .bind(crate::auth::now())
    .execute(pool)
    .await?;
    Ok(())
}

async fn unread_count(pool: &Pool, sub: &str) -> ApiResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications WHERE user_sub = $1 AND read_at IS NULL",
    )
    .bind(sub)
    .fetch_one(pool)
    .await?)
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    unread_only: Option<String>,
}

async fn list_notifications(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let limit = q.limit.unwrap_or(30).clamp(1, 100);
    let offset = q.offset.unwrap_or(0).max(0);
    if !state.is_janus() {
        return Ok(Json(serde_json::json!({
            "notifications": [], "unread_count": 0, "total": 0,
            "limit": limit, "offset": offset,
        })));
    }
    let unread_only = matches!(q.unread_only.as_deref(), Some("1") | Some("true"));
    let filter = if unread_only { " AND read_at IS NULL" } else { "" };
    let total: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM notifications WHERE user_sub = $1{filter}"
    ))
    .bind(&user.sub)
    .fetch_one(&state.pool)
    .await?;
    let rows = sqlx::query_as::<_, NotificationRow>(&format!(
        "SELECT {COLUMNS} FROM notifications WHERE user_sub = $1{filter} \
         ORDER BY created_at DESC, id DESC LIMIT $2 OFFSET $3"
    ))
    .bind(&user.sub)
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(serde_json::json!({
        "notifications": rows.iter().map(notification_json).collect::<Vec<_>>(),
        "unread_count": unread_count(&state.pool, &user.sub).await?,
        "total": total,
        "limit": limit,
        "offset": offset,
    })))
}

async fn get_unread_count(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
) -> ApiResult<Json<serde_json::Value>> {
    let count = if state.is_janus() {
        unread_count(&state.pool, &user.sub).await?
    } else {
        0
    };
    Ok(Json(serde_json::json!({ "unread_count": count })))
}

fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "notification not found".into())
}

async fn mark_read(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    if !state.is_janus() {
        return Err(not_found());
    }
    // Idempotent: re-marking a read notification keeps its first
    // read_at and still answers 200 — a double-click is not an error.
    let result = sqlx::query(
        "UPDATE notifications SET read_at = COALESCE(read_at, $1) \
         WHERE id = $2 AND user_sub = $3",
    )
    .bind(crate::auth::now())
    .bind(id)
    .bind(&user.sub)
    .execute(&state.pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(not_found());
    }
    let row = sqlx::query_as::<_, NotificationRow>(&format!(
        "SELECT {COLUMNS} FROM notifications WHERE id = $1 AND user_sub = $2"
    ))
    .bind(id)
    .bind(&user.sub)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(serde_json::json!({
        "notification": notification_json(&row),
        "unread_count": unread_count(&state.pool, &user.sub).await?,
    })))
}

async fn mark_all_read(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
) -> ApiResult<Json<serde_json::Value>> {
    if !state.is_janus() {
        return Ok(Json(serde_json::json!({ "marked_read": 0, "unread_count": 0 })));
    }
    let result = sqlx::query(
        "UPDATE notifications SET read_at = $1 WHERE user_sub = $2 AND read_at IS NULL",
    )
    .bind(crate::auth::now())
    .bind(&user.sub)
    .execute(&state.pool)
    .await?;
    Ok(Json(serde_json::json!({
        "marked_read": result.rows_affected(),
        "unread_count": 0,
    })))
}

async fn delete_notification(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !state.is_janus() {
        return Err(not_found());
    }
    let result = sqlx::query("DELETE FROM notifications WHERE id = $1 AND user_sub = $2")
        .bind(id)
        .bind(&user.sub)
        .execute(&state.pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

pub fn notification_routes() -> Router<AuthState> {
    Router::new()
        .route("/api/notifications", get(list_notifications))
        .route("/api/notifications/unread-count", get(get_unread_count))
        .route("/api/notifications/read-all", post(mark_all_read))
        .route(
            "/api/notifications/{id}",
            axum::routing::delete(delete_notification),
        )
        .route("/api/notifications/{id}/read", post(mark_read))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthMode;
    use crate::tests::{add_session, auth_test_app, call};

    fn kinds(body: &str) -> Vec<String> {
        serde_json::from_str::<serde_json::Value>(body).unwrap()["notifications"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["kind"].as_str().unwrap().to_string())
            .collect()
    }

    async fn inbox(
        app: &axum::Router,
        session: &(String, String),
    ) -> (Vec<String>, serde_json::Value) {
        let (status, body) = call(app, "GET", "/api/notifications?limit=100",
                                  Some(session), false, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        (kinds(&body), serde_json::from_str(&body).unwrap())
    }

    #[test]
    fn safe_link_internal_only() {
        assert_eq!(safe_link("/clubs/ve3-test"), "/clubs/ve3-test");
        assert_eq!(safe_link("/"), "/");
        assert_eq!(safe_link("//evil.example/x"), "/");
        assert_eq!(safe_link("https://evil.example"), "/");
        assert_eq!(safe_link("/\\evil.example"), "/");
        assert_eq!(safe_link(""), "/");
        assert_eq!(safe_link("clubs/ve3"), "/");
    }
    #[tokio::test]
    async fn club_event_matrix_and_recipient_isolation() {
        let (app, pool) = auth_test_app(AuthMode::Janus).await;
        let owner = add_session(&pool, "owner-sub", &["login", "read", "edit", "admin"]).await;
        let member = add_session(&pool, "member-sub", &["login", "read"]).await;
        let reader = add_session(&pool, "reader-sub", &["login", "read"]).await;
        let outsider = add_session(&pool, "outsider-sub", &["login", "read"]).await;
        let api_only = add_session(&pool, "api-sub", &["api"]).await;

        // Anonymous 401; api-only role is not a personal layer.
        for (m, uri) in [("GET", "/api/notifications"),
                         ("GET", "/api/notifications/unread-count"),
                         ("POST", "/api/notifications/read-all"),
                         ("POST", "/api/notifications/1/read"),
                         ("DELETE", "/api/notifications/1")] {
            assert_eq!(call(&app, m, uri, None, false, None).await.0,
                       StatusCode::UNAUTHORIZED, "{m} {uri}");
        }
        assert_eq!(call(&app, "GET", "/api/notifications", Some(&api_only), false, None)
                   .await.0, StatusCode::FORBIDDEN);

        // Creating a club notifies nobody (self-action).
        let (status, _) = call(&app, "POST", "/api/clubs", Some(&owner), true,
            Some(serde_json::json!({"name":"VE3 Notify Club"}))).await;
        assert_eq!(status, StatusCode::CREATED);
        let slug = "ve3-notify-club";
        assert_eq!(inbox(&app, &owner).await.0.len(), 0);

        // Join requested -> owner only, with actor + link + message.
        let (_, body) = call(&app, "POST", &format!("/api/clubs/{slug}/join-requests"),
            Some(&member), true, Some(serde_json::json!({"message":"please let me in"}))).await;
        let req_id: i64 = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_i64().unwrap();
        let (owner_kinds, owner_inbox) = inbox(&app, &owner).await;
        assert_eq!(owner_kinds, ["club_join_requested"]);
        let first = &owner_inbox["notifications"][0];
        assert_eq!(first["actor_sub"], "member-sub");
        assert_eq!(first["link_url"], format!("/clubs/{slug}"));
        assert!(first["body"].as_str().unwrap().contains("please let me in"));
        assert_eq!(owner_inbox["unread_count"], 1);
        assert_eq!(inbox(&app, &member).await.0.len(), 0);
        assert_eq!(inbox(&app, &outsider).await.0.len(), 0);
        let (_, body) = call(&app, "GET", "/api/notifications/unread-count",
                             Some(&owner), false, None).await;
        assert!(body.contains("\"unread_count\":1"), "{body}");

        // Approved -> requester.
        assert_eq!(call(&app, "POST",
                        &format!("/api/clubs/{slug}/join-requests/{req_id}/approve"),
                        Some(&owner), true, None).await.0, StatusCode::OK);
        assert_eq!(inbox(&app, &member).await.0, ["club_join_approved"]);

        // Declined -> requester; owner got the second request notice.
        let (_, body) = call(&app, "POST", &format!("/api/clubs/{slug}/join-requests"),
            Some(&reader), true, Some(serde_json::json!({}))).await;
        let req_id: i64 = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_i64().unwrap();
        assert_eq!(call(&app, "POST",
                        &format!("/api/clubs/{slug}/join-requests/{req_id}/decline"),
                        Some(&owner), true, None).await.0, StatusCode::OK);
        assert_eq!(inbox(&app, &reader).await.0, ["club_join_declined"]);
        assert_eq!(inbox(&app, &owner).await.0.len(), 2);

        // Direct add -> added user.
        assert_eq!(call(&app, "POST", &format!("/api/clubs/{slug}/members"),
                        Some(&owner), true,
                        Some(serde_json::json!({"user_sub":"reader-sub"}))).await.0,
                   StatusCode::CREATED);
        assert_eq!(inbox(&app, &reader).await.0,
                   ["club_member_added", "club_join_declined"]);

        // Deactivate/reactivate notify once per actual change.
        for status in ["inactive", "inactive", "active"] {
            assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}/members/reader-sub"),
                            Some(&owner), true,
                            Some(serde_json::json!({"status": status}))).await.0,
                       StatusCode::OK);
        }
        assert_eq!(inbox(&app, &reader).await.0,
                   ["club_member_reactivated", "club_member_deactivated",
                    "club_member_added", "club_join_declined"]);

        // Share toggle notifies nobody (privacy choice).
        let owner_before = inbox(&app, &owner).await.0.len();
        let reader_before = inbox(&app, &reader).await.0.len();
        assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}/share"),
                        Some(&reader), true,
                        Some(serde_json::json!({"share_logbook": true}))).await.0,
                   StatusCode::OK);
        assert_eq!(inbox(&app, &owner).await.0.len(), owner_before);
        assert_eq!(inbox(&app, &reader).await.0.len(), reader_before);

        // Removal -> affected member.
        assert_eq!(call(&app, "DELETE", &format!("/api/clubs/{slug}/members/reader-sub"),
                        Some(&owner), true, None).await.0, StatusCode::OK);
        assert_eq!(inbox(&app, &reader).await.0[0], "club_member_removed");

        // Leaving -> owner.
        assert_eq!(call(&app, "POST", &format!("/api/clubs/{slug}/leave"),
                        Some(&member), true, None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(inbox(&app, &owner).await.0[0], "club_member_left");

        // Pagination + unread filter + recipient isolation.
        let (_, page) = call(&app, "GET", "/api/notifications?limit=1&offset=1",
                             Some(&reader), false, None).await;
        let page: serde_json::Value = serde_json::from_str(&page).unwrap();
        assert_eq!(page["notifications"].as_array().unwrap().len(), 1);
        assert_eq!(page["total"], 5);
        let member_note_id = inbox(&app, &member).await.1["notifications"][0]["id"]
            .as_i64().unwrap();
        assert_eq!(call(&app, "POST", &format!("/api/notifications/{member_note_id}/read"),
                        Some(&reader), true, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, "DELETE", &format!("/api/notifications/{member_note_id}"),
                        Some(&reader), true, None).await.0, StatusCode::NOT_FOUND);

        // Mark one read (idempotent), unread_only shrinks, mark all.
        let reader_note_id = inbox(&app, &reader).await.1["notifications"][0]["id"]
            .as_i64().unwrap();
        for _ in 0..2 {
            let (status, body) = call(&app, "POST",
                &format!("/api/notifications/{reader_note_id}/read"),
                Some(&reader), true, None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert!(body.contains("\"unread_count\":4"), "{body}");
        }
        let (_, body) = call(&app, "GET", "/api/notifications?unread_only=1",
                             Some(&reader), false, None).await;
        assert_eq!(kinds(&body).len(), 4);
        let (status, body) = call(&app, "POST", "/api/notifications/read-all",
                                  Some(&reader), true, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("\"marked_read\":4"), "{body}");
        assert_eq!(inbox(&app, &reader).await.1["unread_count"], 0);
        // Delete own; second delete is 404.
        assert_eq!(call(&app, "DELETE", &format!("/api/notifications/{reader_note_id}"),
                        Some(&reader), true, None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, "DELETE", &format!("/api/notifications/{reader_note_id}"),
                        Some(&reader), true, None).await.0, StatusCode::NOT_FOUND);

        // Club deleted -> its members (not the owner/actor); the
        // notice survives with club_id nulled and the name in text.
        assert_eq!(call(&app, "POST", &format!("/api/clubs/{slug}/members"),
                        Some(&owner), true,
                        Some(serde_json::json!({"user_sub":"outsider-sub"}))).await.0,
                   StatusCode::CREATED);
        let owner_before = inbox(&app, &owner).await.0.len();
        assert_eq!(call(&app, "DELETE", &format!("/api/clubs/{slug}"),
                        Some(&owner), true, None).await.0, StatusCode::NO_CONTENT);
        let (outsider_kinds, outsider_inbox) = inbox(&app, &outsider).await;
        assert_eq!(outsider_kinds, ["club_deleted", "club_member_added"]);
        assert!(outsider_inbox["notifications"][0]["club_id"].is_null());
        assert!(outsider_inbox["notifications"][0]["title"].as_str().unwrap()
                    .contains("VE3 Notify Club"));
        assert_eq!(inbox(&app, &owner).await.0.len(), owner_before);
    }

    #[tokio::test]
    async fn standalone_notifications_empty() {
        let (app, _pool) = auth_test_app(AuthMode::Standalone).await;
        let (status, body) = call(&app, "GET", "/api/notifications", None, false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("\"notifications\":[]"), "{body}");
        assert!(body.contains("\"unread_count\":0"), "{body}");
        let (status, body) = call(&app, "GET", "/api/notifications/unread-count",
                                  None, false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("\"unread_count\":0"), "{body}");
        assert_eq!(call(&app, "POST", "/api/notifications/read-all", None, false, None)
                   .await.0, StatusCode::OK);
        assert_eq!(call(&app, "POST", "/api/notifications/1/read", None, false, None)
                   .await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, "DELETE", "/api/notifications/1", None, false, None)
                   .await.0, StatusCode::NOT_FOUND);
        // Local user otherwise unaffected.
        assert_eq!(call(&app, "GET", "/api/log", None, false, None).await.0, StatusCode::OK);
    }
}
