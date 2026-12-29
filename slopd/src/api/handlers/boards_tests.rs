//! Exercise the public protobuf routes with the same codec as slopctl.
use super::*;
use crate::shared::{http_wire, protocol::routes};
use axum::{body::Body, http::Request};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call(app: &App, cap: &Cap, body: Option<Value>) -> Value {
    let (status, value) = response(app, cap, body).await;
    assert_eq!(status, StatusCode::OK);
    value
}

async fn response(app: &App, cap: &Cap, body: Option<Value>) -> (StatusCode, Value) {
    let method = if body.is_some() { "POST" } else { "GET" };
    let bytes = body
        .map(|value| http_wire::encode_request(method, routes::BOARDS, value).unwrap())
        .unwrap_or_default();
    let reply = crate::api::router(app.clone())
        .layer(Extension(cap.clone()))
        .oneshot(
            Request::builder()
                .method(method)
                .uri(routes::BOARDS)
                .header("content-type", http_wire::CONTENT_TYPE)
                .body(Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    if reply.status() != StatusCode::OK {
        return (reply.status(), Value::Null);
    }
    let data = axum::body::to_bytes(reply.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        StatusCode::OK,
        http_wire::decode_response(method, routes::BOARDS, &data).unwrap(),
    )
}

async fn board_app() -> App {
    let app = crate::application::test_application(crate::config::Config {
        projects: vec![
            crate::config::ProjectCfg {
                id: "0000000000000002".into(),
                name: "A".into(),
                temp: true,
                ..Default::default()
            },
            crate::config::ProjectCfg {
                id: "0000000000000001".into(),
                name: "Another".into(),
                temp: true,
                ..Default::default()
            },
        ],
        sessions: vec![
            crate::config::SessionCfg::named("reviewer").in_project("Another"),
            crate::config::SessionCfg {
                name: "moderator".into(),
                project: "Another".into(),
                permissions: crate::config::AgentPermissions {
                    board_access: crate::config::BoardAccess::Admin,
                    boards: crate::config::BoardScope::All,
                    ..Default::default()
                },
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    for (board, name, prefix) in [
        ("0000000000000001", "Another", "Another"),
        ("0000000000000002", "A", "root"),
    ] {
        call(
            &app,
            &Cap::Root,
            Some(json!({"board":board,"action":"enable-board","text":name,"prefix":prefix})),
        )
        .await;
    }
    app
}

async fn save_worktree(app: &App, id: &str, name: &str) {
    let tree = crate::worktrees::Worktree {
        id: id.into(),
        project_id: "0000000000000001".into(),
        name: name.into(),
        path: format!("/checkouts/{name}"),
        repository: "/checkouts/repository".into(),
        ..Default::default()
    };
    app.workspace
        .configuration
        .save_worktrees(&crate::worktrees::Store {
            worktrees: vec![tree],
        })
        .await
        .unwrap();
}

/// A board whose first card, `Another-1`, links the real worktree `feature`.
struct LinkedCard {
    app: App,
    agent: Cap,
    board: Value,
    root: std::path::PathBuf,
    head: String,
    _dir: tempfile::TempDir,
}

impl LinkedCard {
    async fn new() -> Self {
        let app = board_app().await;
        let root = crate::worktrees::tests::repo();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("feature");
        let head = crate::test_support::run_git(&root, &["rev-parse", "HEAD"])
            .trim()
            .to_owned();
        crate::worktrees::allocate(&root, &path, "feature", &head)
            .await
            .unwrap();
        app.workspace
            .configuration
            .save_worktrees(&crate::worktrees::Store {
                worktrees: vec![crate::worktrees::Worktree {
                    id: "00000000000000aa".into(),
                    project_id: "0000000000000001".into(),
                    name: "feature".into(),
                    path: path.to_string_lossy().into_owned(),
                    repository: root.join(".git").to_string_lossy().into_owned(),
                    phase: crate::worktrees::WorktreePhase::Ready,
                    ..Default::default()
                }],
            })
            .await
            .unwrap();
        let agent = Cap::scoped("reviewer");
        let board = call(&app, &agent, None).await["boards"][0].clone();
        let card = Self {
            app,
            agent,
            board,
            root,
            head,
            _dir: dir,
        };
        let column = card.board["columns"][0]["id"].clone();
        card.edit(json!({"action":"add-card", "column":column, "text":"Feature"}))
            .await;
        let linked = card
            .edit(json!({"action":"link", "card":"Another-1", "kind":"worktree", "text":"feature"}))
            .await;
        assert_eq!(reviewed_head(&linked, 0), "");
        card
    }

    async fn edit(&self, mut edit: Value) -> Value {
        edit["board"] = self.board["id"].clone();
        call(&self.app, &self.agent, Some(edit)).await
    }
}

impl Drop for LinkedCard {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.root));
    }
}

/// The pin on the first link of a column's first card.
fn reviewed_head(catalog: &Value, column: usize) -> &Value {
    &catalog["boards"][0]["columns"][column]["cards"][0]["links"][0]["reviewed_head"]
}

#[tokio::test]
async fn moving_a_linked_card_into_review_reads_and_pins_its_real_head() {
    let card = LinkedCard::new().await;
    let review = card.board["columns"][3]["id"].clone();
    let moved = card
        .edit(json!({"action":"move-card", "card":"Another-1", "column":review}))
        .await;
    assert_eq!(reviewed_head(&moved, 3), &json!(card.head));
}

#[tokio::test]
async fn restoring_a_linked_card_into_review_reads_and_pins_its_real_head() {
    let card = LinkedCard::new().await;
    let review = card.board["columns"][3]["id"].clone();
    card.edit(json!({"action":"archive-card", "card":"Another-1"}))
        .await;
    let restored = card
        .edit(json!({"action":"restore-card", "card":"Another-1", "column":review}))
        .await;
    assert_eq!(reviewed_head(&restored, 3), &json!(card.head));
}

#[tokio::test]
async fn agent_and_human_observe_one_ordered_card_with_its_discussion() {
    let app = board_app().await;
    // A worktree link names the checkout; the board stores the record's ID.
    save_worktree(&app, "00000000000000aa", "project-boards").await;
    let agent = Cap::scoped("reviewer");
    let edit = |action: &str| json!({"action":action,"board":"0000000000000001"});
    let mut add = edit("add-column");
    add["text"] = json!("Review");
    let catalog = call(&app, &Cap::Root, Some(add)).await;
    let columns = &catalog["boards"][1]["columns"];
    let first = &columns[0]["id"];
    let review = &columns[4]["id"];
    let mut add = edit("add-card");
    add["column"] = first.clone();
    add["text"] = json!("Check UI");
    let catalog = call(&app, &Cap::Root, Some(add)).await;
    let id = &catalog["boards"][1]["columns"][0]["cards"][0]["id"];
    for (action, text) in [
        ("assign", "reviewer"),
        ("link", "project-boards"),
        ("comment", "Ready for review"),
    ] {
        let mut op = edit(action);
        op["card"] = id.clone();
        op["text"] = json!(text);
        op["kind"] = json!("worktree");
        call(&app, &agent, Some(op)).await;
    }
    let mut move_column = edit("move-column");
    move_column["column"] = review.clone();
    move_column["before"] = first.clone();
    call(&app, &Cap::Root, Some(move_column)).await;
    let mut move_card = edit("move-card");
    move_card["card"] = id.clone();
    move_card["column"] = review.clone();
    let committed = call(&app, &Cap::Root, Some(move_card)).await;
    assert_eq!(
        call(&app, &agent, None).await["boards"],
        json!([committed["boards"][1]])
    );
    let column = &committed["boards"][1]["columns"][0];
    assert_eq!(&column["id"], review);
    let card = &column["cards"][0];
    assert_eq!(&card["id"], id);
    assert_eq!(card["assignee"], "reviewer");
    assert_eq!(card["comments"][0]["author"], "reviewer");
    assert_eq!(card["links"][0]["target"], "00000000000000aa");
    let other = &committed["boards"][0];
    let cross = json!({"action":"move-card","board":other["id"],"column":other["columns"][0]["id"],"card":card["key"]});
    assert_eq!(
        response(&app, &Cap::Root, Some(cross)).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(call(&app, &Cap::Root, None).await, committed);
    let original = &card["comments"][0];
    let mut revision = edit("edit-comment");
    revision["card"] = id.clone();
    revision["entry_id"] = original["id"].clone();
    revision["text"] = json!("Reviewed");
    assert_eq!(
        response(&app, &agent, Some(revision.clone())).await.0,
        StatusCode::FORBIDDEN
    );
    let revised = call(&app, &Cap::Root, Some(revision)).await;
    let mut expected = original.clone();
    expected["text"] = json!("Reviewed");
    assert_eq!(
        revised["boards"][1]["columns"][0]["cards"][0]["comments"],
        json!([expected])
    );
    let mut repeated = edit("title");
    repeated["card"] = card["key"].clone();
    repeated["text"] = json!("Updated");
    call(&app, &agent, Some(repeated.clone())).await;
    let snapshot = call(&app, &agent, Some(repeated)).await;
    let card = &snapshot["boards"][0]["columns"][0]["cards"][0];
    for (action, field) in [
        ("remove-comment", "comments"),
        ("remove-activity", "activity"),
    ] {
        let entries = card[field].as_array().unwrap();
        let target = entries.last().unwrap()["id"].as_i64().unwrap();
        let mut op = edit(action);
        op["card"] = card["key"].clone();
        op["text"] = json!(target.to_string());
        let before = call(&app, &agent, None).await;
        assert_eq!(
            response(&app, &agent, Some(op.clone())).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(call(&app, &agent, None).await, before);
        let moderator = Cap::scoped("moderator");
        let after = call(&app, &moderator, Some(op)).await;
        let retained = after["boards"][1]["columns"][0]["cards"][0][field]
            .as_array()
            .unwrap();
        assert_eq!(retained, &entries[..entries.len() - 1]);
    }
}

#[tokio::test]
async fn saved_board_and_attachment_permissions_apply_to_the_same_credential() {
    use crate::config::{AgentPermissions, transactions::ConfigMutation};
    let app = board_app().await;
    let cap = Cap::scoped("reviewer");
    let save = |permissions: AgentPermissions| {
        let app = app.clone();
        async move {
            app.sessions
                .configuration()
                .update_cfg(ConfigMutation::Agents, |cfg| {
                    let agent = cfg
                        .sessions
                        .iter_mut()
                        .find(|agent| agent.name == "reviewer")
                        .unwrap();
                    agent.permissions = permissions;
                    Ok(())
                })
                .await
                .unwrap()
        }
    };
    let catalog = call(&app, &cap, None).await;
    let column = &catalog["boards"][0]["columns"][0]["id"];
    let catalog = call(
        &app,
        &cap,
        Some(json!({"board":"0000000000000001","action":"add-card","column":column,"text":"Test"})),
    )
    .await;
    assert_eq!(
        catalog["boards"][0]["columns"][0]["cards"][0]["key"],
        "Another-1"
    );
    let link = json!({"board":"0000000000000001","card":"Another-1","action":"link","kind":"task","text":"assignment"});
    save(AgentPermissions {
        board_access: crate::config::BoardAccess::Read,
        ..Default::default()
    })
    .await;
    assert_eq!(
        response(&app, &cap, Some(link.clone())).await.0,
        StatusCode::FORBIDDEN
    );
    let read = call(&app, &cap, None).await;
    assert_eq!(read["boards"], catalog["boards"]);
    assert_eq!(read["can_write"], false);
    save(AgentPermissions::default()).await;
    call(&app, &cap, Some(link)).await;
    save(AgentPermissions {
        board_access: crate::config::BoardAccess::Off,
        ..Default::default()
    })
    .await;
    assert_eq!(response(&app, &cap, None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        get_boards(
            State(app),
            Extension(cap),
            Query(BoardFilter {
                task: Some("assignment".into()),
                since: None,
                archived: false,
                ..Default::default()
            })
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn reverse_lookup_and_mutations_only_expose_selected_boards() {
    let app = board_app().await;
    let reviewer = Cap::scoped("reviewer");
    let moderator = Cap::scoped("moderator");
    let root = call(&app, &Cap::Root, None).await;
    for board in root["boards"].as_array().unwrap() {
        let id = board["id"].as_str().unwrap();
        let add = json!({"board":id,"action":"add-card","column":board["columns"][0]["id"],"text":"review"});
        call(&app, &Cap::Root, Some(add)).await;
        let link = json!({"board":id,"card":format!("{}-1",board["prefix"].as_str().unwrap()),"action":"link","kind":"task","text":"assignment"});
        call(&app, &Cap::Root, Some(link)).await;
    }
    let linked = |cap| {
        get_boards(
            State(app.clone()),
            Extension(cap),
            Query(BoardFilter {
                task: Some("assignment".into()),
                since: None,
                archived: false,
                ..Default::default()
            }),
        )
    };
    let every = linked(moderator.clone()).await.unwrap().0;
    assert_eq!(every.boards.len(), 2);
    // An agent that sees several boards is told which one is its project's.
    assert_eq!(every.own_board, "0000000000000001");
    assert_eq!(linked(Cap::Root).await.unwrap().0.own_board, "");
    let projected = linked(reviewer.clone()).await.unwrap().0;
    assert_eq!(projected.boards.len(), 1);
    assert_eq!(projected.boards[0].id, "0000000000000001");
    let hidden =
        json!({"board":"0000000000000002","card":"root-1","action":"comment","text":"hidden"});
    assert_eq!(
        response(&app, &reviewer, Some(hidden)).await.0,
        StatusCode::FORBIDDEN
    );
    for action in [
        "set-prefix",
        "remove-card",
        "remove-column",
        "remove-comment",
        "remove-activity",
        "delete-archive",
    ] {
        let edit =
            json!({"board":"0000000000000001","card":"Another-1","action":action,"text":"1"});
        assert_eq!(
            response(&app, &reviewer, Some(edit)).await.0,
            StatusCode::FORBIDDEN
        );
    }
    let edit = json!({"board":"0000000000000002","card":"root-1","action":"remove-card"});
    call(&app, &moderator, Some(edit)).await;
    assert_eq!(linked(moderator).await.unwrap().0.boards.len(), 1);
}

#[tokio::test]
async fn disabling_board_hides_cards_until_project_enables_it_again() {
    let app = board_app().await;
    let id = "0000000000000001";
    let catalog = call(&app, &Cap::Root, None).await;
    let column = &catalog["boards"][1]["columns"][0]["id"];
    call(
        &app,
        &Cap::Root,
        Some(json!({"board":id,"action":"add-card","column":column,"text":"Keep"})),
    )
    .await;
    let disable = json!({"board":id,"action":"disable-board"});
    assert_eq!(
        response(&app, &Cap::scoped("moderator"), Some(disable.clone()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let hidden = call(&app, &Cap::Root, Some(disable)).await;
    assert_eq!(hidden["boards"].as_array().unwrap().len(), 1);
    let restored = call(
        &app,
        &Cap::Root,
        Some(json!({"board":id,"action":"enable-board","text":"Tasks","prefix":"T"})),
    )
    .await;
    assert_eq!(restored["boards"][1]["name"], "Tasks");
    assert_eq!(
        restored["boards"][1]["columns"][0]["cards"][0]["key"],
        "T-1"
    );
}

#[test]
fn card_metadata_edits_need_write_but_entry_removal_needs_admin() {
    use crate::config::BoardAccess;
    let access = |action: &str| {
        required_access(Some(&wire::BoardEdit {
            action: action.into(),
            ..Default::default()
        }))
    };
    for action in [
        "priority",
        "label",
        "unlabel",
        "add-check",
        "check",
        "uncheck",
        "edit-check",
        "remove-check",
        "attach",
        "detach",
    ] {
        assert_eq!(access(action), BoardAccess::Write, "{action}");
    }
    assert_eq!(access("remove-comment"), BoardAccess::Admin);
    assert_eq!(required_access(None), BoardAccess::Read);
}

/// POST an encoded edit directly: pictures are too large to build as JSON values.
async fn post_edit(app: &App, cap: &Cap, edit: &wire::BoardEdit) -> StatusCode {
    use prost::Message;
    crate::api::router(app.clone())
        .layer(Extension(cap.clone()))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(routes::BOARDS)
                .header("content-type", http_wire::CONTENT_TYPE)
                .body(Body::from(edit.encode_to_vec()))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn pictures_above_the_default_body_limit_round_trip_for_readers_of_their_board() {
    let app = board_app().await;
    let reviewer = Cap::scoped("reviewer");
    let root = call(&app, &Cap::Root, None).await;
    for board in root["boards"].as_array().unwrap() {
        let add = json!({"board":board["id"],"action":"add-card","column":board["columns"][0]["id"],"text":"shot"});
        call(&app, &Cap::Root, Some(add)).await;
    }
    let picture = |board: &str, card: &str, kind: &str, data: Vec<u8>| wire::BoardEdit {
        action: "attach".into(),
        board: board.into(),
        card: card.into(),
        kind: kind.into(),
        text: "screen.png".into(),
        data,
        ..Default::default()
    };
    let large = vec![7u8; 3 * 1024 * 1024];
    let own = picture("0000000000000001", "Another-1", "image/png", large.clone());
    assert_eq!(post_edit(&app, &reviewer, &own).await, StatusCode::OK);
    let hidden = picture("0000000000000002", "root-1", "image/png", vec![1, 2, 3]);
    assert_eq!(post_edit(&app, &Cap::Root, &hidden).await, StatusCode::OK);
    let mut script = own.clone();
    script.kind = "text/html".into();
    assert_eq!(
        post_edit(&app, &reviewer, &script).await,
        StatusCode::CONFLICT
    );
    let too_large = picture(
        "0000000000000001",
        "Another-1",
        "image/png",
        vec![0; crate::application::boards::ATTACHMENT_LIMIT + 1],
    );
    assert_ne!(post_edit(&app, &reviewer, &too_large).await, StatusCode::OK);

    let catalog = call(&app, &Cap::Root, None).await;
    let attachment_id = |board: usize| {
        let attachments = &catalog["boards"][board]["columns"][0]["cards"][0]["attachments"];
        assert_eq!(attachments.as_array().unwrap().len(), 1);
        attachments[0]["id"].as_str().unwrap().to_owned()
    };
    let (own_id, hidden_id) = (attachment_id(1), attachment_id(0));
    let fetch = |cap: Cap, id: String| get_attachment(State(app.clone()), Extension(cap), Path(id));
    let fetched = fetch(reviewer.clone(), own_id.clone()).await.unwrap().0;
    assert_eq!(
        (fetched.mime.as_str(), fetched.data.len()),
        ("image/png", large.len())
    );
    assert_eq!(
        fetch(reviewer.clone(), hidden_id.clone())
            .await
            .unwrap_err()
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(fetch(Cap::Root, hidden_id).await.unwrap().0.data, [1, 2, 3]);

    let detach =
        json!({"board":"0000000000000001","card":"Another-1","action":"detach","text":own_id});
    let card = &call(&app, &reviewer, Some(detach)).await["boards"][0]["columns"][0]["cards"][0];
    assert!(card["attachments"].as_array().is_none_or(Vec::is_empty));
    assert_eq!(
        fetch(reviewer, own_id).await.unwrap_err().0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn scoped_reads_are_conditional_within_their_scope() {
    let app = board_app().await;
    let read = |cap: Cap, since: Option<String>| {
        get_boards(
            State(app.clone()),
            Extension(cap),
            Query(BoardFilter {
                since,
                ..Default::default()
            }),
        )
    };
    let full = read(Cap::Root, None).await.unwrap().0;
    assert!(!full.revision.is_empty());
    let same = read(Cap::Root, Some(full.revision.clone()))
        .await
        .unwrap()
        .0;
    assert!(same.unchanged && same.boards.is_empty() && same.can_admin);
    // Permissions shape a scoped view, so its revision names the scope: the host's
    // revision is not current for it, nor is one agent's for another's view.
    let scoped_read = read(Cap::scoped("reviewer"), Some(full.revision))
        .await
        .unwrap()
        .0;
    assert!(!scoped_read.unchanged && scoped_read.boards.len() == 1);
    assert!(!scoped_read.revision.is_empty());
    let again = read(Cap::scoped("reviewer"), Some(scoped_read.revision.clone()))
        .await
        .unwrap()
        .0;
    assert!(again.unchanged && again.boards.is_empty() && !again.can_admin);
    let other = read(Cap::scoped("moderator"), Some(scoped_read.revision))
        .await
        .unwrap()
        .0;
    assert!(!other.unchanged && other.boards.len() == 2);
}

/// Catalog reads are the largest replies a client fetches; a remote peer that accepts gzip
/// gets them compressed, a loopback peer as is (SW-646).
#[tokio::test]
async fn catalog_reads_are_gzipped_for_remote_peers() {
    let app = board_app().await;
    let root = call(&app, &Cap::Root, None).await;
    let board = &root["boards"][0];
    let description = "a long card description that repeats\n".repeat(1024);
    let add = json!({"board":board["id"],"action":"add-card","column":board["columns"][0]["id"],"text":"Big","description":description});
    call(&app, &Cap::Root, Some(add)).await;

    let fetch = |peer: &str| {
        let mut request = Request::builder()
            .method("GET")
            .uri(routes::BOARDS)
            .header("accept-encoding", "gzip")
            .body(Body::empty())
            .unwrap();
        request.extensions_mut().insert(axum::extract::ConnectInfo(
            peer.parse::<std::net::SocketAddr>().unwrap(),
        ));
        crate::api::router(app.clone())
            .layer(Extension(Cap::Root))
            .oneshot(request)
    };
    let remote = fetch("192.0.2.7:4000").await.unwrap();
    assert_eq!(remote.status(), StatusCode::OK);
    assert_eq!(remote.headers()["content-encoding"], "gzip");
    let packed = axum::body::to_bytes(remote.into_body(), usize::MAX)
        .await
        .unwrap();
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&packed[..]), &mut data).unwrap();
    assert!(packed.len() < data.len() / 4);
    let catalog = http_wire::decode_response("GET", routes::BOARDS, &data).unwrap();
    let cards = catalog["boards"][0]["columns"][0]["cards"]
        .as_array()
        .unwrap();
    assert!(cards.iter().any(|card| card["description"] == description));

    let local = fetch("127.0.0.1:4000").await.unwrap();
    assert!(!local.headers().contains_key("content-encoding"));
}
