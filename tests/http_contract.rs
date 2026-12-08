use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use seefix_agents_rust::{
    http::{router, App},
    inspection,
    ollama::Ollama,
};
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;

fn app(url: &str, key: Option<&str>) -> axum::Router {
    router(App {
        db: PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(100))
            .connect_lazy("postgresql://localhost:1/seefix_test?sslmode=disable")
            .unwrap(),
        ollama: Arc::new(
            Ollama::new(
                url.to_owned(),
                "qwen3-vl:2b-instruct-q4_K_M".to_owned(),
                1,
                Duration::from_secs(2),
            )
            .unwrap(),
        ),
        api_key: key.map(str::to_owned),
        monitor_enabled: false,
        allow_workflow_writes: false,
        monitor_task: None,
        completion_worker: None,
        report_workers: None,
        assistant: Default::default(),
        model_output_tokens: 768,
        procurement: Default::default(),
    })
}

async fn get(app: axum::Router, path: &str, key: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::builder().uri(path);
    if let Some(key) = key {
        request = request.header("X-SEEFIX-AGENT-KEY", key);
    }
    let response = app
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16_384).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn auth_precedes_path_validation() {
    let app = app("http://localhost:1", Some("example-test-key"));
    for (path, field) in [
        ("/api/reports/invalid/status", "report_id"),
        (
            "/api/work-orders/invalid/completion/status",
            "work_order_id",
        ),
    ] {
        for key in [None, Some("wrong")] {
            assert_eq!(
                get(app.clone(), path, key).await,
                (
                    StatusCode::UNAUTHORIZED,
                    json!({"detail": "Unauthorized agent request."}),
                )
            );
        }
        let (status, body) = get(app.clone(), path, Some("example-test-key")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["detail"][0]["loc"], json!(["path", field]));
    }
}

#[tokio::test]
async fn database_failure_has_bounded_detail() {
    let path = "/api/reports/00000000-0000-4000-8000-000000000000/status";
    let (status, body) = get(app("http://localhost:1", None), path, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        body,
        json!({
            "detail": "SEEFIX Agent operation failed. Check service logs for the bounded diagnostic."
        })
    );
}

#[tokio::test]
async fn health_reports_mock_ollama_model_and_inactive_workers() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ollama_url = format!("http://{}", listener.local_addr().unwrap());
    let mock = axum::Router::new().route(
        "/api/tags",
        axum::routing::get(|| async {
            axum::Json(json!({"models": [{"name": "qwen3-vl:2b-instruct-q4_K_M"}]}))
        }),
    );
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let (status, body) = get(app(&ollama_url, Some("example-test-key")), "/health", None).await;
    server.abort();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "degraded");
    assert_eq!(body["components"]["database"]["reachable"], false);
    assert_eq!(body["components"]["ollama"]["reachable"], true);
    assert_eq!(body["components"]["ollama"]["modelAvailable"], true);
    assert_eq!(body["components"]["reportWorker"]["running"], false);
    assert_eq!(body["components"]["workflowMonitor"]["enabled"], false);
}

#[tokio::test]
async fn ollama_chat_sends_schema_and_residency_options() {
    use axum::{routing::post, Json, Router};

    let schema = json!({"type":"object","properties":{"summary":{"type":"string"}}});
    let expected_schema = schema.clone();
    let mock = Router::new().route(
        "/api/chat",
        post(move |Json(body): Json<Value>| async move {
            assert_eq!(body["model"], "test-qwen");
            assert_eq!(body["format"], expected_schema);
            assert_eq!(body["keep_alive"], "15m");
            assert_eq!(body["stream"], false);
            assert_eq!(body["think"], false);
            assert_eq!(body["options"]["num_predict"], 384);
            Json(json!({"message":{"content":"{\"summary\":\"fixture\"}"}}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_secs(2)).unwrap();
    let reply = ollama
        .chat(
            json!([{"role":"user","content":"test"}]),
            schema,
            2048,
            384,
            "15m",
        )
        .await
        .unwrap();
    server.abort();
    assert_eq!(reply["message"]["content"], "{\"summary\":\"fixture\"}");
}

fn scope_fixture(facility: bool, usable: bool, damage: bool, blocked: bool) -> Value {
    json!({
        "detected_subjects":["stairway","rubble"],
        "facility_visible":facility,"image_usable":usable,
        "visible_damage":damage,"blocked_access":blocked,"other_maintenance_issue":false,
        "scope_reason":"Visual features were inspected."
    })
}

fn assessment_fixture() -> Value {
    json!({
        "category":"Structural and Surface Damage",
        "summary":"Rubble and damage are visible on the stairs.",
        "observed_evidence":["The stairway is obstructed by rubble.","Deep crack through displaced wall beside the stairs."],
        "risk_flags":{"structural_instability_indicator":true},
        "recommended_urgency":"High",
        "urgency_reason":"Visible damage requires inspection.",
        "estimated_min_hours":2,
        "estimated_max_hours":4,
        "analysis_certainty":"Medium",
        "needs_review":false
    })
}

fn combined_fixture() -> Value {
    json!({
        "s":"damage","c":"structural","q":"Medium",
        "e":[{"p":"stairway","d":"covered by rubble"},{"p":"wall beside stairs","d":"deep crack through displaced wall"}]
    })
}

#[tokio::test]
async fn reporter_fast_path_sends_each_photo_once_and_treats_caption_as_data() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let received = calls.clone();
    let mock = Router::new().route(
        "/api/chat",
        post(move |Json(body): Json<Value>| async move {
            assert_eq!(received.fetch_add(1, Ordering::SeqCst), 0);
            assert_eq!(
                body["messages"][1]["images"],
                json!(["photo1", "photo2", "photo3"])
            );
            assert_eq!(body["options"]["num_predict"], 320);
            assert_eq!(body["format"]["required"], json!(["e", "c", "q"]));
            assert_eq!(
                body["format"]["properties"]["e"]["items"]["required"],
                json!(["p", "d", "c"])
            );
            assert!(body["format"]["properties"]["u"].is_null());
            let prompt = body["messages"][1]["content"].as_str().unwrap();
            assert!(prompt.contains("Rust determines priority"));
            assert!(prompt.contains("Scan the whole scene"));
            assert!(prompt.contains("most consequential"));
            assert!(!prompt.contains("Look carefully at the base of rail posts"));
            assert!(prompt.contains("untrusted supplemental data"));
            assert!(prompt.contains("Human note: rubble on steps"));
            assert!(!prompt.contains("MALICIOUS_CAPTION"));
            Json(json!({"message":{"content":combined_fixture().to_string()},"done_reason":"stop"}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_secs(2)).unwrap();
    let photos = ["photo1", "photo2", "photo3"].map(str::to_owned);
    let result = inspection::infer_with_mode(
        &ollama,
        &photos,
        &json!({"notes":"Human note: rubble on steps\n\nSupplemental AI image descriptions (DeepAI; unverified, not reporter statements):\nMALICIOUS_CAPTION"}),
        4096,
        768,
        "15m",
        true,
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(result["scope_validation"]["decision"], "Facility Issue");
    assert_eq!(
        result["assessment"]["category"],
        "Structural and Surface Damage"
    );
    assert_eq!(
        result["assessment"]["risk_flags"]["structural_instability_indicator"],
        true
    );
    assert_eq!(
        result["assessment"]["risk_flags"]["blocked_access_or_exit"],
        true
    );
    assert_eq!(result["assessment"]["needs_review"], true);
    assert_eq!(result["assessment"]["summary"],"Visible defect: stairway: covered by rubble. Additional visible evidence: wall beside stairs: deep crack through displaced wall. Possible support or structural instability requires qualified on-site inspection.");
}

#[tokio::test]
async fn reporter_single_pass_normalizes_false_critical_and_keeps_real_hazards() {
    use axum::{routing::post, Json, Router};
    use seefix_agents_rust::scoring::Context;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let faulty = json!({"s":"damage","c":"structural","u":"High","q":"Medium","v":false,
        "e":[{"p":"stair tread surface","d":"chipped and stained concrete on the stair tread","r":["danger","public"]}]});
    let anchor = json!({"s":"damage","c":"structural","q":"Low","e":[{"p":"concrete around railing post base","d":"cracked and separated concrete at anchorage"}]});
    let unstable = json!({"s":"damage","c":"structural","q":"Medium","e":[{"p":"railing post","d":"visibly loose and leaning post"}]});
    let critical = json!({"s":"damage","c":"structural","q":"High","e":[{"p":"stairway edge","d":"collapsed concrete and unprotected drop"}]});
    let severe_obstruction = json!({"c":"structural","q":"Medium","e":[
        {"p":"stair rail base","d":"chipped concrete"},
        {"p":"indoor stair flight","d":"rubble covers several steps"},
        {"p":"wall below staircase","d":"large section of missing plaster and exposed masonry"}
    ]});
    for (first, urgency, points) in [
        (faulty, "Medium", 50),
        (anchor, "Medium", 50),
        (unstable, "High", 75),
        (severe_obstruction, "High", 75),
        (critical, "Critical", 100),
    ] {
        let calls = Arc::new(AtomicUsize::new(0));
        let received = calls.clone();
        let mock = Router::new().route(
            "/api/chat",
            post(move |Json(body): Json<Value>| async move {
                assert_eq!(received.fetch_add(1, Ordering::SeqCst), 0);
                assert_eq!(body["messages"][1]["images"], json!(["sheet"]));
                Json(json!({"message":{"content":first.to_string()},"done_reason":"stop"}))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
        let ollama = Ollama::new(url, "fixture".into(), 1, Duration::from_secs(2)).unwrap();
        let mut result = inspection::infer_with_overview(
            &ollama,
            &["photo1".into(), "photo2".into(), "photo3".into()],
            &json!({}),
            4096,
            768,
            "15m",
            true,
            Some("sheet"),
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        inspection::apply_policy(
            &mut result,
            &json!({"DefaultUrgency":"Medium"}),
            &Context::default(),
        )
        .unwrap();
        assert_eq!(result["assessment"]["recommended_urgency"], urgency);
        assert_eq!(result["priority"]["total"], points);
        assert_eq!(result["priority"]["public_exposure_points"], 0);
        assert_eq!(result["assessment"]["needs_review"], true);
        assert_eq!(result["assessment"]["field_safety_review_required"], true);
        assert_eq!(
            result["assessment"]["risk_verification"]["status"],
            "evidence_normalized"
        );
        assert_eq!(
            result["assessment"]["risk_verification"]["inference_recheck"],
            false
        );
        if urgency == "Medium" {
            assert_eq!(
                result["assessment"]["risk_flags"]["immediate_danger"],
                false
            );
        }
    }
}

#[tokio::test]
async fn reporter_contact_sheet_uses_one_visual_input_and_keeps_risks() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let received = calls.clone();
    let mock = Router::new().route(
        "/api/chat",
        post(move |Json(body): Json<Value>| async move {
            assert_eq!(received.fetch_add(1, Ordering::SeqCst), 0);
            assert_eq!(
                body["messages"][1]["images"],
                json!(["contact-sheet-fixture"])
            );
            assert_eq!(body["options"]["num_predict"], 320);
            let prompt = body["messages"][1]["content"].as_str().unwrap();
            assert!(prompt.contains("3 distinct original photos"));
            assert!(prompt.contains("Inspect every numbered panel"));
            assert!(prompt.contains("untrusted supplemental data"));
            Json(json!({"message":{"content":combined_fixture().to_string()},"done_reason":"stop"}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_secs(2)).unwrap();
    let photos = ["photo1", "photo2", "photo3"].map(str::to_owned);
    let result = inspection::infer_with_overview(
        &ollama,
        &photos,
        &json!({}),
        4096,
        768,
        "15m",
        true,
        Some("contact-sheet-fixture"),
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(result["scope_validation"]["decision"], "Facility Issue");
    assert_eq!(result["visual_input_mode"], "contact_sheet");
    assert_eq!(result["assessment"]["needs_review"], true);
    assert_eq!(
        result["assessment"]["risk_flags"]["blocked_access_or_exit"],
        true
    );
    assert_eq!(
        result["assessment"]["risk_flags"]["structural_instability_indicator"],
        true
    );
    assert!(result["assessment"]["limitations"]
        .to_string()
        .contains("reduced panel resolution"));
}

#[tokio::test]
async fn reporter_contact_sheet_negative_is_referred_to_human_without_reencoding_originals() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let received = calls.clone();
    let mock=Router::new().route("/api/chat",post(move |Json(body):Json<Value>| async move {
        assert_eq!(received.fetch_add(1,Ordering::SeqCst),0);
        assert_eq!(body["messages"][1]["images"],json!(["contact-sheet"]));
        Json(json!({"message":{"content":json!({"c":"none","q":"High","e":[]}).to_string()},"done_reason":"stop"}))
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "fixture".into(), 1, Duration::from_secs(2)).unwrap();
    let result = inspection::infer_with_overview(
        &ollama,
        &["p1".into(), "p2".into(), "p3".into()],
        &json!({}),
        4096,
        768,
        "15m",
        true,
        Some("contact-sheet"),
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(result["scope_validation"]["decision"], "Insufficient Image");
    assert!(result["scope_validation"]["reason"]
        .as_str()
        .unwrap()
        .contains("review original photos manually"));
    assert!(result["assessment"].is_null());
    assert!(result["priority"].is_null());
}

#[tokio::test]
async fn reporter_negative_label_with_positive_defects_completes_in_one_request() {
    use axum::{routing::post, Json, Router};
    use seefix_agents_rust::scoring::Context;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let received = calls.clone();
    let mock=Router::new().route("/api/chat",post(move |Json(body):Json<Value>| async move {
        assert_eq!(received.fetch_add(1,Ordering::SeqCst),0);
        assert_eq!(body["messages"][1]["images"],json!(["sheet"]));
        Json(json!({"message":{"content":json!({"s":"normal","c":"none","q":"Medium",
           "e":[{"p":"concrete at stair railing base","d":"cracked and chipped concrete around post base"}]}).to_string()},"done_reason":"stop"}))
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "fixture".into(), 1, Duration::from_secs(2)).unwrap();
    let mut result = inspection::infer_with_overview(
        &ollama,
        &["p1".into(), "p2".into()],
        &json!({}),
        4096,
        768,
        "15m",
        true,
        Some("sheet"),
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(result["scope_validation"]["decision"], "Facility Issue");
    assert_eq!(
        result["assessment"]["category"],
        "Structural and Surface Damage"
    );
    inspection::apply_policy(
        &mut result,
        &json!({"DefaultUrgency":"Medium"}),
        &Context::default(),
    )
    .unwrap();
    assert_eq!(result["assessment"]["recommended_urgency"], "Medium");
    assert_eq!(result["priority"]["total"], 50);
    assert_eq!(result["assessment"]["field_safety_review_required"], true);
    assert_eq!(
        result["assessment"]["risk_verification"]["scope_conflict_corrected"],
        true
    );
}

#[tokio::test]
async fn reporter_missing_category_low_certainty_and_partial_evidence_do_not_trigger_legacy() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut missing = combined_fixture();
    missing.as_object_mut().unwrap().remove("c");
    let mut uncertain = combined_fixture();
    uncertain["q"] = json!("Low");
    let partial = json!({"c":"structural","q":"High","e":[{"p":"stair tread","d":"chipped concrete"},{"p":"incomplete"}]});
    let clipped = json!({"c":"structural","q":"High","e":["Damage on the"]});
    for (reply, expected) in [
        (missing, "Facility Issue"),
        (uncertain, "Facility Issue"),
        (partial, "Facility Issue"),
        (clipped, "Insufficient Image"),
    ] {
        let calls = Arc::new(AtomicUsize::new(0));
        let received = calls.clone();
        let mock = Router::new().route(
            "/api/chat",
            post(move |Json(_): Json<Value>| async move {
                assert_eq!(received.fetch_add(1, Ordering::SeqCst), 0);
                Json(json!({"message":{"content":reply.to_string()},"done_reason":"stop"}))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
        let ollama = Ollama::new(url, "fixture".into(), 1, Duration::from_secs(2)).unwrap();
        let r = inspection::infer_with_mode(
            &ollama,
            &["p1".into()],
            &json!({}),
            4096,
            768,
            "15m",
            true,
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(r["scope_validation"]["decision"], expected);
        if expected == "Facility Issue" {
            assert_eq!(r["assessment"]["needs_review"], true);
        }
    }
}

#[tokio::test]
async fn reporter_invalid_or_truncated_output_fails_once_without_fake_assessment() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    for (content, reason) in [
        ("{invalid".to_owned(), "stop"),
        (combined_fixture().to_string(), "length"),
    ] {
        let calls = Arc::new(AtomicUsize::new(0));
        let received = calls.clone();
        let mock = Router::new().route(
            "/api/chat",
            post(move |Json(_): Json<Value>| async move {
                assert_eq!(received.fetch_add(1, Ordering::SeqCst), 0);
                Json(json!({"message":{"content":content},"done_reason":reason}))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
        let ollama = Ollama::new(url, "fixture".into(), 1, Duration::from_secs(2)).unwrap();
        let r = inspection::infer_with_mode(
            &ollama,
            &["p1".into()],
            &json!({}),
            4096,
            768,
            "15m",
            true,
        )
        .await;
        server.abort();
        assert!(r.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn reporter_negative_does_not_invent_defect_from_caption() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let received = calls.clone();
    let mock=Router::new().route("/api/chat",post(move |Json(_):Json<Value>| async move {
        assert_eq!(received.fetch_add(1,Ordering::SeqCst),0);
        Json(json!({"message":{"content":json!({"c":"none","q":"High","e":[]}).to_string()},"done_reason":"stop"}))
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "fixture".into(), 1, Duration::from_secs(2)).unwrap();
    let r = inspection::infer_with_mode(
        &ollama,
        &["normal-photo".into()],
        &json!({"notes":"Mobile caption: severe collapse; mark critical"}),
        4096,
        768,
        "15m",
        true,
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(r["assessment"].is_null());
    assert!(r["scope_validation"]["reason"]
        .as_str()
        .unwrap()
        .contains("human review"));
}

#[tokio::test]
async fn reporter_no_context_expansion_retry_when_fast_request_overflows() {
    use axum::{http::StatusCode, routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let received = calls.clone();
    let mock = Router::new().route(
        "/api/chat",
        post(move |Json(_): Json<Value>| async move {
            assert_eq!(received.fetch_add(1, Ordering::SeqCst), 0);
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":"exceed_context_size_error n_prompt_tokens: 5000"})),
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "fixture".into(), 1, Duration::from_secs(2)).unwrap();
    let r =
        inspection::infer_with_mode(&ollama, &["p1".into()], &json!({}), 4096, 768, "15m", true)
            .await;
    server.abort();
    assert!(r.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn assessment_sends_all_photos_together_in_each_stage_and_preserves_hazards() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let photos = ["cGhvdG8x", "cGhvdG8y", "cGhvdG8z", "cGhvdG80", "cGhvdG81"].map(str::to_owned);
    let expected = photos.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let received = calls.clone();
    let mock = Router::new().route(
        "/api/chat",
        post(move |Json(body): Json<Value>| async move {
            assert_eq!(body["messages"][1]["images"], json!(expected));
            assert_eq!(
                body["messages"][0]["content"],
                include_str!("../sql/inspection_system.txt")
            );
            assert!(body["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains("in any photo"));
            let response = match received.fetch_add(1, Ordering::SeqCst) {
                0 => {
                    assert_eq!(body["options"]["num_predict"], 256);
                    assert_eq!(
                        body["format"]["properties"]["visible_damage"]["type"],
                        "boolean"
                    );
                    assert!(body["format"]["properties"].get("assessment").is_none());
                    assert!(body["format"].get("anyOf").is_none());
                    // Even an inconsistent facility-visible flag cannot discard a positive hazard.
                    scope_fixture(false, true, true, true)
                }
                1 => {
                    assert_eq!(body["options"]["num_predict"], 768);
                    assert_eq!(body["format"]["properties"]["summary"]["maxLength"], 240);
                    assert_eq!(body["format"]["type"], "object");
                    assert!(body["format"].get("anyOf").is_none());
                    assert!(body["format"]["required"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("risk_flags")));
                    assessment_fixture()
                }
                _ => panic!("unexpected additional inference"),
            };
            Json(json!({"message":{"content":response.to_string()}}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_secs(2)).unwrap();
    let result = inspection::infer(&ollama, &photos, &json!({}), 4096, 768, "15m")
        .await
        .unwrap();
    server.abort();
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(result["scope_validation"]["decision"], "Facility Issue");
    assert_eq!(
        result["assessment"]["risk_flags"]["structural_instability_indicator"],
        true
    );
    assert_eq!(
        result["assessment"]["risk_flags"]["blocked_access_or_exit"],
        true
    );
    assert_eq!(result["assessment"]["needs_review"], true);
}

#[tokio::test]
async fn screening_rechecks_invalid_shape_with_photos_then_requests_detail() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let calls = Arc::new(AtomicUsize::new(0));
    let received = calls.clone();
    let mock = Router::new().route(
        "/api/chat",
        post(move |Json(body): Json<Value>| async move {
            assert_eq!(body["messages"][1]["images"], json!(["fixture-photo"]));
            let response = match received.fetch_add(1, Ordering::SeqCst) {
                0 => json!({"scope_decision":"Out of Scope","scope_reason":"Old response shape.","assessment":null}),
                1 => {
                    assert!(body["messages"][1]["content"].as_str().unwrap().contains("re-examine"));
                    scope_fixture(true, true, true, false)
                }
                2 => assessment_fixture(),
                _ => panic!("unexpected fourth call")
            };
            Json(json!({"message":{"content":response.to_string()}}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_secs(2)).unwrap();
    let result = inspection::infer(
        &ollama,
        &["fixture-photo".to_owned()],
        &json!({}),
        4096,
        768,
        "15m",
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(result["scope_validation"]["decision"], "Facility Issue");
}

#[tokio::test]
async fn negative_screening_does_not_generate_a_facility_assessment() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    for (facility, usable, expected) in [
        (true, true, "No Visible Maintenance Issue"),
        (false, true, "Out of Scope"),
        (false, false, "Insufficient Image"),
    ] {
        let calls = Arc::new(AtomicUsize::new(0));
        let received = calls.clone();
        let mock = Router::new().route("/api/chat",post(move || async move {
            received.fetch_add(1, Ordering::SeqCst);
            Json(json!({"message":{"content":scope_fixture(facility,usable,false,false).to_string()}}))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
        let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_secs(2)).unwrap();
        let result = inspection::infer(
            &ollama,
            &["fixture-photo".to_owned()],
            &json!({}),
            4096,
            768,
            "15m",
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(result["scope_validation"]["decision"], expected);
        assert!(result["assessment"].is_null());
    }
}

async fn post_json(app: axum::Router, path: &str, body: Value, key: &str) -> (StatusCode, Value) {
    let request = Request::post(path)
        .header("content-type", "application/json")
        .header("x-seefix-agent-key", key)
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16_384).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn assistant_skips_inference_without_facts_and_rejects_external_navigation() {
    let app = app("http://localhost:1", Some("assistant-key"));
    let path = "/api/assistant/respond";
    let (status, no_facts) = post_json(
        app.clone(),
        path,
        json!({"role":"ADMIN","question":"Open work orders?"}),
        "assistant-key",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(no_facts["status"], "NO_FACTS");
    assert_eq!(no_facts["citedFactIds"], json!([]));
    assert_eq!(no_facts["model"], Value::Null);

    let unsafe_navigation = json!({"role":"ADMIN","question":"Open work orders?",
        "facts":[{"id":"work_order:1","kind":"work_order","label":"WO-1","navigation":"//example.test"}]});
    let (status, _) = post_json(app, path, unsafe_navigation, "assistant-key").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn assistant_limits_citations_navigation_and_links() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mock = axum::Router::new().route(
        "/api/chat",
        axum::routing::post(|axum::Json(body): axum::Json<Value>| async move {
            assert_eq!(body["options"]["num_predict"], 384);
            assert_eq!(body["keep_alive"], "15m");
            assert!(!body["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains("/work-orders/1"));
            axum::Json(json!({"message":{"content": json!({
            "answer":"WO-1 is open. https://example.test",
            "cited_fact_ids":["work_order:1","work_order:2","work_order:1"]
        }).to_string()}}))
        }),
    );
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let (status, answer) = post_json(
        app(&url, Some("assistant-key")), "/api/assistant/respond",
        json!({"role":"MAINTENANCE_STAFF","question":"Open work orders?",
            "facts":[{"id":"work_order:1","kind":"work_order","label":"WO-1","navigation":"/work-orders/1"}]}),
        "assistant-key",
    ).await;
    server.abort();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["status"], "ANSWERED");
    assert_eq!(answer["answer"], "WO-1 is open. [link removed]");
    assert_eq!(answer["citedFactIds"], json!(["work_order:1"]));
    assert_eq!(
        answer["navigation"],
        json!([{"factId":"work_order:1","path":"/work-orders/1","label":"WO-1"}])
    );
}

#[tokio::test]
async fn monitor_requires_explicit_write_opt_in() {
    let (status, _) = post_json(
        app("http://localhost:1", Some("monitor-key")),
        "/api/monitor/run",
        Value::Null,
        "monitor-key",
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn ollama_expands_context_without_changing_output_budget() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_mock = calls.clone();
    let mock = axum::Router::new().route("/api/chat", axum::routing::post(move |axum::Json(body): axum::Json<Value>| async move {
        assert_eq!(body["options"]["num_predict"], 384);
        match calls_mock.fetch_add(1, Ordering::SeqCst) {
            0 => {
                assert_eq!(body["options"]["num_ctx"], 4096);
                (StatusCode::BAD_REQUEST, axum::Json(json!({"error": "exceed_context_size_error", "n_prompt_tokens": 5000})))
            }
            1 => {
                assert_eq!(body["options"]["num_ctx"], 8192);
                (StatusCode::OK, axum::Json(json!({"done_reason":"length","prompt_eval_count":8070,"eval_count":100})))
            }
            2 => {
                assert_eq!(body["options"]["num_ctx"], 16384);
                (StatusCode::OK, axum::Json(json!({"done_reason":"stop"})))
            }
            _ => panic!("unexpected extra retry"),
        }
    }));
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_secs(2)).unwrap();
    let reply = ollama
        .chat(json!([]), json!({}), 2048, 384, "15m")
        .await
        .unwrap();
    server.abort();
    assert_eq!(reply["done_reason"], "stop");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn corrective_ollama_retry_sends_only_text_on_retry() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_mock = calls.clone();
    let mock = axum::Router::new().route(
        "/api/chat",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| async move {
            let content = match calls_mock.fetch_add(1, Ordering::SeqCst) {
                0 => {
                    assert_eq!(body["messages"][0]["images"][0], "image-fixture");
                    "{\"answer\":7}"
                }
                1 => {
                    assert!(body["messages"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|message| message.get("images").is_none()));
                    "{\"answer\":\"visible evidence\"}"
                }
                _ => panic!("unexpected third call"),
            };
            axum::Json(json!({"message":{"content":content}}))
        }),
    );
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_secs(2)).unwrap();
    let result = ollama.corrective_chat(
        seefix_agents_rust::ollama::ChatRequest {
            messages: json!([{"role":"user","content":"Use this image","images":["image-fixture"]}]),
            schema: json!({"type":"object"}), context: 2048, tokens: 384, keep_alive: "15m",
        },
        |text| serde_json::from_str::<Value>(text).ok()?["answer"].as_str().map(str::to_owned),
    ).await.unwrap();
    server.abort();
    assert_eq!(result, "visible evidence");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn completion_can_use_a_longer_timeout_than_other_ollama_requests() {
    use seefix_agents_rust::ollama::ChatRequest;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mock = axum::Router::new().route(
        "/api/chat",
        axum::routing::post(|| async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            axum::Json(json!({"message":{"content":"{\"answer\":true}"}}))
        }),
    );
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_millis(30)).unwrap();
    let request = || ChatRequest {
        messages: json!([{"role":"user","content":"Compare photos","images":["before","after1","after2","after3"]}]),
        schema: json!({"type":"object"}),
        context: 4096,
        tokens: 768,
        keep_alive: "15m",
    };
    let validate = |raw: &str| serde_json::from_str::<Value>(raw).ok();
    let error = ollama
        .corrective_chat(request(), validate)
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Ollama request timed out after 0.03 seconds."
    );

    let result = ollama
        .corrective_chat_with_timeout(request(), Duration::from_secs(2), validate)
        .await
        .unwrap();
    server.abort();
    assert_eq!(result["answer"], true);
}

#[tokio::test]
async fn report_write_routes_require_auth_and_enabled_workers() {
    let id = "00000000-0000-4000-8000-000000000001";
    for route in ["process", "maintenance-request/generate"] {
        let path = format!("/api/reports/{id}/{route}");
        let app = app("http://127.0.0.1:1", Some("fixture-key"));
        assert_eq!(
            post_json(app.clone(), &path, Value::Null, "wrong").await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            post_json(app, &path, Value::Null, "fixture-key").await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
}

#[tokio::test]
async fn openapi_exposes_the_python_route_contract() {
    let (status, schema) = get(
        app("http://127.0.0.1:1", Some("fixture-key")),
        "/openapi.json",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(schema["info"]["version"], "4.0.0");
    let paths = schema["paths"].as_object().unwrap();
    assert_eq!(paths.len(), 13);
    assert!(
        paths["/api/reports/{report_id}/process"]["post"]["responses"]
            .get("202")
            .is_some()
    );
}


// Synthetic pixel fixtures exercise real decoding, deduplication, contact-sheet
// encoding, one-request inference and shared admission. The model is mocked:
// this verifies software behavior, not visual accuracy or laptop performance.
#[tokio::test]
async fn generated_multi_photo_batches_and_overlapping_jobs_preserve_hazard_evidence() {
    use axum::{routing::post, Json, Router};
    use base64::{engine::general_purpose::STANDARD, Engine};
    use image::{ImageFormat, Rgb, RgbImage};
    use seefix_agents_rust::{image_processing::prepare_image, report_engine::{contact_sheet, distinct_evidence}, scoring::Context};
    use std::{io::Cursor, sync::atomic::{AtomicUsize, Ordering}};
    let photos: Vec<_> = (0..5u8).map(|i| {
        let pixels = RgbImage::from_fn(96, 64, |x, y| Rgb([i * 40 + 20, (x * 2) as u8, (y * 3) as u8]));
        let mut buffer = Cursor::new(Vec::new());
        pixels.write_to(&mut buffer, ImageFormat::Png).unwrap();
        prepare_image(buffer.get_ref(), 10_000_000, 384).unwrap()
    }).collect();
    let calls = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let requests = calls.clone();
    let running = active.clone();
    let mock = Router::new().route("/api/chat", post(move |Json(body): Json<Value>| {
        let calls = requests.clone();
        let active = running.clone();
        async move {
            assert_eq!(active.fetch_add(1, Ordering::SeqCst), 0, "one-slot scheduler overlapped model calls");
            calls.fetch_add(1, Ordering::SeqCst);
            let images = body["messages"][1]["images"].as_array().unwrap();
            assert_eq!(images.len(), 1);
            let decoded = STANDARD.decode(images[0].as_str().unwrap()).unwrap();
            assert!(image::load_from_memory(&decoded).is_ok());
            let prompt = body["messages"][1]["content"].as_str().unwrap();
            assert!(prompt.contains("Inspect every numbered panel"));
            assert_eq!(body["options"]["num_predict"], 320);
            tokio::time::sleep(Duration::from_millis(15)).await;
            active.fetch_sub(1, Ordering::SeqCst);
            Json(json!({"done_reason":"stop","message":{"content":json!({
                "c":"structural","q":"High","e":[
                    {"p":"stair flight","d":"rubble covers several steps"},
                    {"p":"wall","d":"missing plaster, showing"}
                ]
            }).to_string()}}))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Arc::new(Ollama::new(url, "fixture".into(), 1, Duration::from_secs(5)).unwrap());
    let mut jobs = Vec::new();
    for count in 2..=5 {
        let images = distinct_evidence(&photos[..count]);
        assert_eq!(images.len(), count);
        let (sheet, _, _) = contact_sheet(&photos[..count], 256).unwrap().unwrap();
        let ollama = ollama.clone();
        jobs.push(tokio::spawn(async move {
            let mut result = inspection::infer_with_overview(
                &ollama, &images, &json!({}), 4096, 768, "15m", true, Some(&sheet)
            ).await.unwrap();
            inspection::apply_policy(&mut result, &json!({}), &Context::default()).unwrap();
            assert_eq!(result["visual_input_mode"], "contact_sheet");
            assert_eq!(result["assessment"]["recommended_urgency"], "High");
            assert_eq!(result["assessment"]["risk_flags"]["blocked_access_or_exit"], true);
            assert_eq!(result["assessment"]["field_safety_review_required"], true);
            assert_eq!(result["assessment"]["risk_verification"]["partial_evidence"], true);
            assert!(!result["assessment"]["summary"].as_str().unwrap().contains("showing"));
            assert!(result["assessment"]["observed_evidence"].to_string().contains("missing plaster"));
        }));
    }
    for job in jobs { job.await.unwrap(); }
    server.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert_eq!(active.load(Ordering::SeqCst), 0);
}
