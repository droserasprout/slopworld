use super::*;
use crate::config::Config;
use axum::http::StatusCode;

fn proto<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Proto<T> {
    Proto(serde_json::from_value(value).unwrap())
}

#[tokio::test]
async fn library_crud_preserves_content_and_rejects_invalid_updates() {
    let m = crate::application::test_application(Config::default());
    let item =
        json!({"name":"test-note", "kind":"prompt", "link":"project", "text":"remember this"});
    assert!(
        create_library_item(State(m.clone()), proto(item.clone()))
            .await
            .unwrap()
            .0
            .ok
    );
    assert_eq!(
        create_library_item(State(m.clone()), proto(item))
            .await
            .unwrap_err()
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        update_library_item(
            State(m.clone()),
            Path("test-note".into()),
            proto(json!({"name":"test-note","kind":"prompt","link":"project","text":""}))
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
    let listed = list_library(State(m.clone())).await.unwrap().0;
    let item = listed
        .library
        .iter()
        .find(|item| item.name.as_deref() == Some("test-note"))
        .unwrap();
    assert_eq!(item.text.as_deref(), Some("remember this"));
    assert!(
        update_library_item(
            State(m.clone()),
            Path("test-note".into()),
            proto(json!({"name":"renamed-note","kind":"prompt","link":"project","text":"updated"}))
        )
        .await
        .unwrap()
        .0
        .ok
    );
    let listed = list_library(State(m.clone())).await.unwrap().0;
    assert!(
        !listed
            .library
            .iter()
            .any(|item| item.name.as_deref() == Some("test-note"))
    );
    assert_eq!(
        listed
            .library
            .iter()
            .find(|item| item.name.as_deref() == Some("renamed-note"))
            .unwrap()
            .text
            .as_deref(),
        Some("updated")
    );
    assert!(
        destroy_library_item(State(m.clone()), Path("renamed-note".into()))
            .await
            .unwrap()
            .0
            .ok
    );
    assert_eq!(
        destroy_library_item(State(m.clone()), Path("renamed-note".into()))
            .await
            .unwrap_err()
            .0,
        StatusCode::BAD_REQUEST
    );
    assert!(m.sessions.config().await.library.is_empty());
}

#[tokio::test]
async fn project_crud_returns_not_found_and_persists_rename() {
    let m = crate::application::test_application(Config::default());
    let project = json!({"name":"test-project", "dir":std::env::temp_dir().to_str().unwrap()});
    assert!(
        create_project(State(m.clone()), proto(project.clone()))
            .await
            .unwrap()
            .0
            .ok
    );
    assert_eq!(
        create_project(State(m.clone()), proto(project.clone()))
            .await
            .unwrap_err()
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        one_project(State(m.clone()), Path("test-project".into()))
            .await
            .unwrap()
            .0
            .name
            .as_deref(),
        Some("test-project")
    );
    let mut renamed = project;
    renamed["name"] = json!("renamed-project");
    assert!(
        update_project(
            State(m.clone()),
            Path("test-project".into()),
            proto(renamed)
        )
        .await
        .unwrap()
        .0
        .ok
    );
    assert_eq!(
        one_project(State(m.clone()), Path("test-project".into()))
            .await
            .unwrap_err()
            .0,
        StatusCode::NOT_FOUND
    );
    let projects = list_projects(State(m.clone()), Query(ProjectsQuery::default()))
        .await
        .unwrap()
        .0
        .projects;
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].name.as_deref(), Some("renamed-project"));
    assert_eq!(
        projects[0].dir.as_deref(),
        Some(std::env::temp_dir().to_str().unwrap())
    );
    assert!(
        destroy_project(State(m.clone()), Path("renamed-project".into()))
            .await
            .unwrap()
            .0
            .ok
    );
    assert!(
        list_projects(State(m), Query(ProjectsQuery::default()))
            .await
            .unwrap()
            .0
            .projects
            .is_empty()
    );
}

#[tokio::test]
async fn missing_library_errands_return_bad_request() {
    let m = crate::application::test_application(Config::default());
    for want in [None, Some(proto(json!({"temp":true})).0)] {
        assert_eq!(
            run_library_item(
                State(m.clone()),
                Path("missing".into()),
                OptionalProto(want),
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn preview_formats_a_path_without_creating_a_temporary_project() {
    let name = format!("preview-{}", uuid::Uuid::new_v4());
    for temp in [false, true] {
        let preview = project_preview(proto(json!({"name":name.clone(),"temp":temp})))
            .await
            .unwrap()
            .0;
        assert_eq!(preview.name, name);
        assert_eq!(preview.temp, temp);
        assert_eq!(
            preview.dir,
            if temp {
                crate::paths::temp_dir(&name)
            } else {
                String::new()
            }
        );
        if temp {
            assert!(!std::path::Path::new(&preview.dir).exists());
        }
    }
}

#[tokio::test]
async fn timer_preview_validates_named_zones_and_run_now_reports_status() {
    let m = crate::application::test_application(Config::default());
    create_library_item(
        State(m.clone()),
        proto(json!({"name":"Standup", "kind":"prompt", "link":"project", "text":"status?"})),
    )
    .await
    .unwrap();
    let timer = json!({"action":"prompt", "trigger":"calendar", "schedule":"Mon..Fri 09:00", "timezone":"America/Montevideo", "prompt":"Standup", "target":"0123456789abcdef"});
    let preview = preview_timer(State(m.clone()), proto(timer.clone()))
        .await
        .unwrap()
        .0;
    assert_eq!(preview.next_at.len(), 3);
    assert!(preview.next_at.windows(2).all(|pair| pair[0] < pair[1]));
    let mut invalid = timer.clone();
    invalid["timezone"] = json!("auto");
    assert_eq!(
        preview_timer(State(m.clone()), proto(invalid))
            .await
            .unwrap_err()
            .0,
        StatusCode::BAD_REQUEST
    );
    create_library_item(
        State(m.clone()),
        proto(json!({"name":"Review timer", "kind":"timer", "link":"project", "timer":timer})),
    )
    .await
    .unwrap();
    assert!(
        run_timer(State(m.clone()), Path("Review timer".into()))
            .await
            .unwrap()
            .0
            .ok
    );
    let reply = list_library(State(m.clone())).await.unwrap().0;
    let item = reply
        .library
        .iter()
        .find(|i| i.name.as_deref() == Some("Review timer"))
        .unwrap();
    assert!(!item.timer.as_ref().unwrap().enabled);
    let status = item.timer_status.as_ref().unwrap();
    assert_eq!(status.state, "Disabled");
    assert_eq!(status.outcome, "Skipped: target missing");
    assert!(status.last_at > 0);
    assert_eq!(
        run_timer(State(m), Path("Standup".into()))
            .await
            .unwrap_err()
            .0,
        StatusCode::BAD_REQUEST
    );
}
