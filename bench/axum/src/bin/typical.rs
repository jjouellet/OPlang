//! Axum + sqlx pool: how most people would write it.
use axum::{extract::{Path, State}, http::StatusCode, routing::get, Router};
use axum_bench::*;
use maud::Markup;
use sqlx::{postgres::PgPoolOptions, PgPool, Row};
type R = Result<Markup, StatusCode>;
fn e(_: sqlx::Error) -> StatusCode { StatusCode::INTERNAL_SERVER_ERROR }
fn row(r: &sqlx::postgres::PgRow) -> Note { Note { id: r.get(0), title: r.get(1), body: r.get(2) } }
async fn one(State(db): State<PgPool>, Path(id): Path<i64>) -> R {
    let r = sqlx::query("SELECT id, title, body FROM note WHERE id = $1").bind(id).fetch_optional(&db).await.map_err(e)?;
    Ok(note(&row(&r.ok_or(StatusCode::NOT_FOUND)?)))
}
async fn all(State(db): State<PgPool>) -> R {
    let r = sqlx::query("SELECT id, title, body FROM note ORDER BY id DESC LIMIT $1").bind(50i64).fetch_all(&db).await.map_err(e)?;
    Ok(list(&r.iter().map(row).collect::<Vec<_>>()))
}
#[tokio::main]
async fn main() {
    let db = PgPoolOptions::new().max_connections(16).connect(&std::env::var("DATABASE_URL").unwrap()).await.unwrap();
    let app = Router::new().route("/hello/{n}", get(|Path(n): Path<String>| async move { hello(&n) }))
        .route("/notes/{id}", get(one)).route("/list", get(all)).with_state(db);
    let l = tokio::net::TcpListener::bind(("127.0.0.1", std::env::var("PORT").unwrap().parse().unwrap())).await.unwrap();
    axum::serve(l, app).await.unwrap();
}
