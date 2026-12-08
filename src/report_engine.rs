use crate::{
    image_processing::PreparedImage, inspection, ollama::Ollama, remote_image::ImageDownloader,
    scoring,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::{
    collections::HashSet,
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

pub struct EngineState {
    pub db: PgPool,
    pub ollama: Arc<Ollama>,
    pub downloader: ImageDownloader,
    pub context: u32,
    pub tokens: u32,
    pub single_pass_enabled: bool,
    pub multi_photo_max_dimension: u32,
    pub multi_photo_contact_sheet_enabled: bool,
    pub contact_sheet_tile_dimension: u32,
    pub multi_photo_deadline: Duration,
    pub keep_alive: String,
    pub thresholds: [i32; 4],
}

impl EngineState {
    pub async fn bundle(&self, report: Uuid) -> Result<Value> {
        Ok(sqlx::query_scalar(include_str!("../sql/report_bundle.sql"))
            .bind(report)
            .fetch_optional(&self.db)
            .await?
            .ok_or("Report was not found.")?)
    }

    pub async fn assess(&self, report: Uuid) -> Result<(Value, Value)> {
        let total_started = Instant::now();
        let bundle = self.bundle(report).await?;
        let bundle_ms = total_started.elapsed().as_millis();
        let photos = bundle["Images"]
            .as_array()
            .filter(|photos| !photos.is_empty())
            .ok_or("Report has no image record.")?;
        let urls: Vec<_> = photos
            .iter()
            .map(|photo| photo.as_str().ok_or("Report image URL is invalid."))
            .collect::<std::result::Result<_, _>>()?;
        let urls = distinct_urls(&urls);
        let prepared = if urls.len() > 1 {
            self.downloader
                .limited_to(self.multi_photo_max_dimension)
                .prepare_many(&urls)
                .await?
        } else {
            self.downloader.prepare_many(&urls).await?
        };
        let started = Instant::now();
        let preparation_ms = total_started.elapsed().as_millis() - bundle_ms;
        let mut metadata = json!({});
        for (key, column) in [
            ("reportNo", "ReportNo"),
            ("description", "Description"),
            ("notes", "Notes"),
            ("building", "Building"),
            ("floor", "Floor"),
            ("roomOrArea", "RoomOrArea"),
            ("gpsLat", "GpsLat"),
            ("gpsLng", "GpsLng"),
        ] {
            if !bundle[column].is_null() && bundle[column] != "" {
                metadata[key] = bundle[column].clone();
            }
        }
        let primary = &prepared[0];
        let images = distinct_evidence(&prepared);
        let compact_multi = self.single_pass_enabled && images.len() > 1;
        let overview = if compact_multi && self.multi_photo_contact_sheet_enabled {
            contact_sheet(&prepared, self.contact_sheet_tile_dimension)?
        } else {
            None
        };
        if let Some((_, width, height)) = &overview {
            eprintln!("SEEFIX report contact_sheet report_id={report} distinct_photos={} visual_images=1 width={width} height={height}", images.len());
        }
        eprintln!(
            "SEEFIX report assessment report_id={report} image_count={} submitted_image_count={} image_max_dimension={} output_tokens={} assessment_mode={} bundle_ms={bundle_ms} preparation_ms={preparation_ms}",
            images.len(), photos.len(),
            prepared.iter().map(|photo| photo.processed_width.max(photo.processed_height)).max().unwrap_or_default(),
            self.tokens, if self.single_pass_enabled {inspection::SINGLE_PASS_VERSION} else {inspection::VERSION}
        );
        let infer = inspection::infer_with_overview(
            &self.ollama,
            &images,
            &metadata,
            self.context,
            self.tokens,
            &self.keep_alive,
            self.single_pass_enabled,
            overview.as_ref().map(|(sheet, _, _)| sheet.as_str()),
        );
        // One fast request, including slot waiting. Cap old 150-second
        // configuration to 75 seconds on fast reports (single or multiple).
        let mut result = if self.single_pass_enabled {
            let deadline = self.multi_photo_deadline.min(Duration::from_secs(75));
            match tokio::time::timeout(deadline, infer).await {
                Ok(outcome) => outcome?,
                Err(_) => {
                    eprintln!(
                        "SEEFIX report fast_deadline report_id={report} deadline_s={} no_legacy_fallback=true",
                        deadline.as_secs()
                    );
                    return Err("Fast report inference exceeded the total deadline; no assessment was accepted.".into());
                }
            }
        } else {
            infer.await?
        };
        result["provider"] = json!("ollama");
        result["model_id"] = json!(self.ollama.model);
        result["prompt_version"] = json!(if result["visual_input_mode"] == "contact_sheet" {
            inspection::CONTACT_SHEET_VERSION
        } else if self.single_pass_enabled {
            inspection::SINGLE_PASS_VERSION
        } else {
            inspection::VERSION
        });
        result["image_count"] = json!(images.len());
        result["submitted_image_count"] = json!(photos.len());
        result["original_width"] = json!(primary.original_width);
        result["original_height"] = json!(primary.original_height);
        result["processed_width"] = json!(primary.processed_width);
        result["processed_height"] = json!(primary.processed_height);
        result["processing_time_ms"] =
            json!(started.elapsed().as_millis().min(i32::MAX as u128) as i32);
        let mut knowledge = Value::Null;
        if let Some(category) = result["assessment"]["category"].as_str() {
            knowledge = self.knowledge_for_assessment(report, &bundle, category, &result).await?;
            // Reference retrieval is optional and bounded. It does not change
            // visual evidence, scores, planning facts or executable policy.
            let observed = result["assessment"]["summary"].as_str().unwrap_or_default();
            let search = format!("{category} {observed}");
            let references = tokio::time::timeout(
                Duration::from_millis(750),
                async {
                    let references = sqlx::query_scalar::<_, Value>(
                        include_str!("../sql/automation_advisory_references.sql"),
                    )
                    .bind(search)
                    .fetch_one(&self.db);
                    let historical = sqlx::query_scalar::<_, i32>(
                        r#"SELECT dbo."AutomationVerifiedHistoricalReferenceCount"($1::text)"#,
                    )
                    .bind(category)
                    .fetch_one(&self.db);
                    tokio::join!(references, historical)
                },
            )
            .await;
            let (public_refs, verified_count) = match references {
                Ok((public_refs, verified_count)) => (
                    public_refs.unwrap_or_else(|_| json!([])),
                    verified_count.ok(),
                ),
                Err(_) => (json!([]), None),
            };
            result["advisory_references"] = public_refs;
            knowledge["verified_historical_reference_count"] = json!(verified_count);
            // Apply hard safety floors and active DB guidance in one pass so
            // the original model urgency is preserved in the audit record.
            let context = scoring::Context {
                recurrence_count: count(&knowledge["recurrence_count"]),
                verification_count: count(&knowledge["verification_count"]),
                age_days: bundle["AgeDays"].as_f64().unwrap_or_default(),
                recurrence_threshold: count(&knowledge["recurrence_threshold"]),
                verification_threshold: count(&knowledge["verification_threshold"]),
            };
            inspection::apply_policy(&mut result, &knowledge["category"], &context)?;
            let planning = crate::report_planning::plan(&result["assessment"], &knowledge);
            result["assessment"]["estimated_min_hours"] = json!(planning.labor_min);
            result["assessment"]["estimated_max_hours"] = json!(planning.labor_max);
            result["assessment"]["planning_estimate"] = serde_json::to_value(&planning)?;
            result["assessment"]["duration_assumptions"] = json!([planning.note()]);
            let history = &knowledge["duration"];
            if !history.is_null() {
                if let Some(assumptions) =
                    result["assessment"]["duration_assumptions"].as_array_mut()
                {
                    assumptions.push(json!(format!(
                        "Historical completed-work-order reference: {} matching record(s), median {:.1} hours, average {:.1} hours.",
                        history["SampleCount"], history["MedianHours"].as_f64().unwrap_or_default(),
                        history["AverageHours"].as_f64().unwrap_or_default()
                    )));
                }
            }
        }
        eprintln!(
            "SEEFIX report assessment ready report_id={report} inference_and_queue_ms={} total_ms={} urgency={} priority={} recurrence={} field_safety_review={}",
            result["processing_time_ms"],total_started.elapsed().as_millis(),result["policy"]["effective_urgency"],result["priority"]["total"],knowledge["recurrence_count"],result["assessment"]["field_safety_review_required"]
        );
        Ok((result, knowledge))
    }

    pub async fn knowledge_for_assessment(&self, id: Uuid, bundle: &Value, category: &str, result: &Value) -> Result<Value> {
        let mut knowledge = self.knowledge(id, bundle, category).await?;
        let mut categories = vec![category.to_owned()];
        if let Some(findings) = result["assessment"]["defect_findings"].as_array() {
            for finding in findings {
                if let Some(hint) = finding["category_hint"].as_str() {
                    if !categories.iter().any(|c| c == hint) {
                        categories.push(hint.to_owned());
                    }
                }
            }
        }
        categories.sort();
        let rows: Vec<Value> = sqlx::query_scalar(r#"
            SELECT to_jsonb(x) FROM (
                SELECT s."Id" AS "SkillId", s."Name" AS "SkillName",
                       max(csr."MinimumProficiencyLevel") AS "MinimumProficiencyLevel",
                       bool_or(csr."IsRequired") AS "IsRequired", bool_or(csr."IsLeadSkill") AS "IsLeadSkill",
                       string_agg(DISTINCT csr."Notes", '; ') AS "Notes"
                FROM dbo."DamageCategories" d
                JOIN dbo."CategorySkillRequirements" csr ON csr."CategoryId"=d."Id"
                JOIN dbo."Skills" s ON s."Id"=csr."SkillId" AND s."IsActive"
                WHERE d."IsActive" AND d."Name"=ANY($1::text[])
                GROUP BY s."Id",s."Name"
            ) x ORDER BY x."IsLeadSkill" DESC,x."IsRequired" DESC,x."SkillName""#)
            .bind(&categories).fetch_all(&self.db).await?;
        let mapped: Vec<String> = sqlx::query_scalar(r#"
            SELECT DISTINCT d."Name" FROM dbo."DamageCategories" d
            JOIN dbo."CategorySkillRequirements" csr ON csr."CategoryId"=d."Id" AND csr."IsLeadSkill"
            JOIN dbo."Skills" s ON s."Id"=csr."SkillId" AND s."IsActive"
            WHERE d."IsActive" AND d."Name"=ANY($1::text[])"#)
            .bind(&categories).fetch_all(&self.db).await?;
        let unmapped: Vec<&String> = categories.iter().filter(|c| !mapped.contains(c)).collect();
        knowledge["skills"] = json!(rows);
        knowledge["required_categories"] = json!(categories);
        knowledge["unmapped_categories"] = json!(unmapped);
        Ok(knowledge)
    }

    pub async fn knowledge(&self, id: Uuid, bundle: &Value, category: &str) -> Result<Value> {
        let category_row: Value = sqlx::query_scalar(include_str!("../sql/report_category.sql"))
            .bind(category)
            .fetch_optional(&self.db)
            .await?
            .ok_or("Active DamageCategories reference missing.")?;
        let category_id: Uuid = category_row["Id"]
            .as_str()
            .ok_or("Category ID missing.")?
            .parse()?;
        let mut settings = self.thresholds;
        let keys = [
            "AgentRecurrenceThreshold",
            "AgentVerificationThreshold",
            "AgentRecurrenceLookbackDays",
            "AgentDuplicateLookbackDays",
        ];
        // Fetch all four settings in one round trip to the remote database.
        if let Ok(values) = sqlx::query_scalar::<_,Value>(
            r#"SELECT COALESCE(jsonb_object_agg("Key","Value"),'{}'::jsonb) FROM "dbo"."SystemSettings" WHERE "Key"=ANY($1::text[])"#
        ).bind(&keys[..]).fetch_one(&self.db).await {
            for (i,key) in keys.iter().enumerate() {
                let value=values[*key].as_i64().or_else(||values[*key].as_str().and_then(|s|s.parse::<i64>().ok()));
                if let Some(value)=value.and_then(|v|i32::try_from(v).ok()) {settings[i]=value.max(1);}
            }
        }
        let mut recurrence = 0;
        let mut duplicates: Vec<Value> = Vec::new();
        if let Some(building) = bundle["Building"].as_str().filter(|text| !text.is_empty()) {
            let created = chrono::DateTime::parse_from_rfc3339(
                bundle["CreatedAt"]
                    .as_str()
                    .ok_or("Report creation time missing.")?,
            )?
            .with_timezone(&chrono::Utc);
            let room = bundle["RoomOrArea"].as_str();
            let floor = bundle["Floor"].as_str();
            // Missing room/area cannot establish recurrence. Skip even the DB
            // query, while still finding building-level duplicate candidates.
            if room.is_some_and(|text| !text.trim().is_empty()) {
                recurrence = sqlx::query_scalar(include_str!("../sql/report_recurrence.sql"))
                    .bind(id)
                    .bind(category)
                    .bind(created)
                    .bind(settings[2])
                    .bind(building)
                    .bind(room)
                    .bind(floor)
                    .fetch_one(&self.db)
                    .await?;
            }
            let since = created
                .checked_sub_signed(chrono::TimeDelta::days(settings[3].into()))
                .ok_or("Duplicate lookback exceeds the supported date range.")?;
            duplicates = sqlx::query_scalar(include_str!("../sql/report_duplicates.sql"))
                .bind(room)
                .bind(room)
                .bind(floor)
                .bind(floor)
                .bind(room)
                .bind(room)
                .bind(floor)
                .bind(floor)
                .bind(id)
                .bind(since)
                .bind(created)
                .bind(category)
                .bind(building)
                .fetch_all(&self.db)
                .await?;
        }
        let (skills, materials, duration, crew, labor, historical): (
            Vec<Value>,
            Vec<Value>,
            Value,
            Value,
            Value,
            Vec<Value>,
        ) = tokio::try_join!(
            sqlx::query_scalar(include_str!("../sql/report_skills.sql"))
                .bind(category_id)
                .fetch_all(&self.db),
            sqlx::query_scalar(include_str!("../sql/report_materials.sql"))
                .bind(category_id)
                .fetch_all(&self.db),
            sqlx::query_scalar(include_str!("../sql/report_duration.sql"))
                .bind(category)
                .fetch_one(&self.db),
            sqlx::query_scalar(include_str!("../sql/report_crew.sql"))
                .bind(category)
                .fetch_one(&self.db),
            async {
                // Actual labor history is optional enrichment; a deployment
                // with an older knowledge view must still produce a report.
                match sqlx::query_scalar::<_, Value>(include_str!("../sql/report_labor.sql"))
                    .bind(category)
                    .fetch_one(&self.db)
                    .await
                {
                    Ok(value) => Ok::<Value, sqlx::Error>(value),
                    Err(_) => {
                        eprintln!("SEEFIX report actual labor history unavailable; using category/inspection planning reference");
                        Ok(Value::Null)
                    }
                }
            },
            sqlx::query_scalar(include_str!("../sql/report_history_materials.sql"))
                .bind(category)
                .fetch_all(&self.db),
        )?;
        Ok(
            json!({"category":category_row,"skills":skills,"materials":materials,
            "duration":history(duration),"crew":history(crew),"labor":history(labor),"historical_materials":historical,
            "recurrence_count":recurrence,"is_recurring":recurrence >= settings[0],
            "recurrence_threshold":settings[0],"verification_threshold":settings[1],
            "verification_count":count(&bundle["VerificationCount"]),"duplicates":duplicates}),
        )
    }

    pub async fn store(
        &self,
        id: Uuid,
        attempt: i32,
        result: &Value,
        knowledge: &Value,
        reassessment: Option<Uuid>,
    ) -> Result<bool> {
        let persistence_started = Instant::now();
        let mut tx = self.db.begin().await?;
        let recurrence = count(&knowledge["recurrence_count"]) as i32;
        let recurring = knowledge["is_recurring"] == true;
        let row = if let Some(job) = reassessment {
            let current: bool = sqlx::query_scalar(
                r#"SELECT "dbo"."FinishAssessmentRegeneration"($1,$2,true,NULL)"#,
            )
            .bind(job)
            .bind(attempt)
            .fetch_one(&mut *tx)
            .await?;
            if !current {
                tx.commit().await?;
                return Ok(false);
            }
            Some(
                sqlx::query(include_str!("../sql/report_reassess.sql"))
                    .bind(id)
                    .bind(result)
                    .bind(recurrence)
                    .bind(recurring)
                    .fetch_one(&mut *tx)
                    .await?,
            )
        } else {
            sqlx::query(include_str!("../sql/report_save.sql"))
                .bind(id)
                .bind(attempt)
                .bind(result)
                .bind(recurrence)
                .bind(recurring)
                .fetch_optional(&mut *tx)
                .await?
        };
        let Some(row) = row else {
            return Ok(false);
        };
        let saved_attempt: i32 = row.try_get("AgentAttemptCount")?;
        sqlx::query(
            r#"INSERT INTO "dbo"."ReportAssessmentHistory"
               ("ReportId","AgentAttemptCount","AnalysisStatus","ScopeDecision","AiCategory","AiRawRecommendedUrgency",
                "AiRecommendedUrgency","PriorityScore","AiProvider","AiModelId","AiPromptVersion","AiPolicyVersion","AssessmentJson","ProcessingTimeMs")
               VALUES ($1,$2,$3::jsonb->>'analysis_status',$3#>>'{scope_validation,decision}',$3#>>'{assessment,category}',
                 $3#>>'{policy,raw_urgency}',$3#>>'{policy,effective_urgency}',($3#>>'{priority,total}')::integer,
                 $3->>'provider',$3->>'model_id',$3->>'prompt_version',$3#>>'{policy,policy_version}',$3,
                 ($3->>'processing_time_ms')::integer)
               ON CONFLICT ("ReportId","AgentAttemptCount") DO NOTHING"#,
        ).bind(id).bind(saved_attempt).bind(result).execute(&mut *tx).await?;
        if reassessment.is_none() {
            if let Some(candidates) = knowledge["duplicates"].as_array().filter(|v| !v.is_empty()) {
                // Preserve the same match data, conflict rules and transaction
                // fencing while avoiding one WAN round trip per candidate.
                sqlx::query(r#"INSERT INTO "dbo"."ReportDuplicateCandidates"
                   ("SourceReportId","CandidateReportId","MatchMethod","MatchScore","MatchReason")
                   SELECT $1, x."Id",'LOCATION_CATEGORY',x."MatchScore",x."MatchReason"
                   FROM jsonb_to_recordset($2::jsonb) AS x("Id" uuid,"MatchScore" float8,"MatchReason" text)
                   ON CONFLICT ("SourceReportId","CandidateReportId") DO UPDATE SET
                     "MatchScore"=EXCLUDED."MatchScore","MatchReason"=EXCLUDED."MatchReason"
                   WHERE "dbo"."ReportDuplicateCandidates"."Status"='PENDING'"#)
                    .bind(id).bind(json!(candidates)).execute(&mut *tx).await?;
            }
            let number: String = row.try_get("ReportNo")?;
            let user: Uuid = row.try_get("ReporterId")?;
            let completed: chrono::DateTime<chrono::Utc> = row.try_get("AgentCompletedAt")?;
            let event = if result["assessment"].is_null() {
                "report.assessment.no_assessment"
            } else {
                "report.assessment.completed"
            };
            outbox(&mut tx, id, &number, saved_attempt, event, "COMPLETED").await?;
            let key = format!("report:{id}:assessment-completed");
            sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1)::bigint)")
                .bind(format!("notification:{user}:{key}"))
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                r#"INSERT INTO "dbo"."Notifications" ("UserId","Type","Title","Message","EntityType","EntityId","Payload","CreatedAt","UpdatedAt")
                    SELECT $1,'REPORT_ASSESSED','Report assessment ready',$2,'REPORT',$3,$4,$5,$5
                    WHERE NOT EXISTS (SELECT 1 FROM "dbo"."Notifications" WHERE "UserId"=$1 AND "Payload"->>'deduplicationKey'=$6)"#,
            ).bind(user).bind(format!("Automated assessment for {number} is ready.")).bind(id)
                .bind(json!({"reportNo":number,"status":"ASSESSED","deduplicationKey":key})).bind(completed).bind(key)
                .execute(&mut *tx).await?;
        }
        // A previously insufficient image can become an assessed facility issue.
        // Queue a draft in the same transaction as the reassessment, so a
        // crash cannot leave the report waiting on missing or stale work.
        // Refresh only agent-generated drafts; never replace a human-authored
        // request or decision. The active-job index prevents duplicate jobs.
        if reassessment.is_some() && result["scope_validation"]["decision"] == "Facility Issue"
            && !result["assessment"].is_null()
        {
            sqlx::query(r#"UPDATE "dbo"."MaintenanceRequestDraftJobs"
                SET "Status"='SUPERSEDED',"FinishedAt"=now(),"LastError"='ASSESSMENT_CHANGED'
                WHERE "ReportId"=$1 AND "Status" IN ('PENDING','PROCESSING')
                  AND "dbo"."IsReportReassessable"($1)
                  AND NOT EXISTS (SELECT 1 FROM "dbo"."MaintenanceRequests" WHERE "ReportId"=$1
                      AND ("Status"<>'DRAFT' OR "AgentGenerated" IS DISTINCT FROM true))"#)
                .bind(id).execute(&mut *tx).await?;
            sqlx::query(r#"INSERT INTO "dbo"."MaintenanceRequestDraftJobs" ("ReportId","Status")
                SELECT $1,'PENDING'
                WHERE "dbo"."IsReportReassessable"($1)
                  AND NOT EXISTS (SELECT 1 FROM "dbo"."MaintenanceRequests" WHERE "ReportId"=$1
                      AND ("Status"<>'DRAFT' OR "AgentGenerated" IS DISTINCT FROM true))
                ON CONFLICT DO NOTHING"#)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        eprintln!(
            "SEEFIX report persisted report_id={id} persistence_ms={}",
            persistence_started.elapsed().as_millis()
        );
        Ok(true)
    }

    pub async fn fail(&self, id: Uuid, attempt: i32, error: &str) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let number: Option<String> = sqlx::query_scalar(
            r#"UPDATE "dbo"."Reports" SET "AgentStatus"='FAILED',"AgentCompletedAt"=now(),"AgentLastError"=$3,"AgentNextRetryAt"=NULL
               WHERE "Id"=$1 AND "AgentAttemptCount"=$2 AND "Status"='SUBMITTED' AND "AgentStatus"='PROCESSING' RETURNING "ReportNo""#,
        ).bind(id).bind(attempt).bind(error).fetch_optional(&mut *tx).await?;
        if let Some(number) = number {
            outbox(
                &mut tx,
                id,
                &number,
                attempt,
                "report.assessment.failed",
                "FAILED",
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

fn distinct_urls<'a>(urls: &[&'a str]) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    urls.iter()
        .copied()
        .filter(|url| seen.insert(*url))
        .collect()
}

pub fn distinct_evidence(prepared: &[PreparedImage]) -> Vec<String> {
    let mut seen = HashSet::new();
    prepared
        .iter()
        .filter(|photo| seen.insert(photo.jpeg_bytes.as_slice()))
        .map(|photo| STANDARD.encode(&photo.jpeg_bytes))
        .collect()
}

/// Build a bounded contact sheet without cropping or omitting any distinct
/// photo. Numbered panels and neutral padding distinguish separate views.
pub fn contact_sheet(
    prepared: &[PreparedImage],
    tile_dimension: u32,
) -> Result<Option<(String, u32, u32)>> {
    use image::{
        codecs::jpeg::JpegEncoder,
        imageops::{self, FilterType},
        Rgb, RgbImage,
    };
    let mut seen = HashSet::new();
    let photos: Vec<_> = prepared
        .iter()
        .filter(|p| seen.insert(p.jpeg_bytes.as_slice()))
        .collect();
    let count = photos.len() as u32;
    // The reporter supports up to five photos. Do not drop evidence if a
    // different client submits more than our bounded overview layout.
    if !(2..=9).contains(&count) {
        return Ok(None);
    }
    let cols = match count {
        2 | 3 => count,
        4 => 2,
        _ => 3,
    };
    let tile = tile_dimension.clamp(192, 384);
    let header = 20;
    let available = tile - 4;
    let fitted: Vec<RgbImage> = photos
        .iter()
        .map(|photo| -> Result<RgbImage> {
            let decoded =
                image::load_from_memory_with_format(&photo.jpeg_bytes, image::ImageFormat::Jpeg)?
                    .into_rgb8();
            Ok(if decoded.width().max(decoded.height()) > available {
                image::DynamicImage::ImageRgb8(decoded)
                    .resize(available, available, FilterType::Triangle)
                    .into_rgb8()
            } else {
                decoded
            })
        })
        .collect::<Result<_>>()?;
    let rows: Vec<_> = fitted
        .chunks(cols as usize)
        .map(|row| {
            (
                row.iter().map(|p| p.width() + 4).sum::<u32>(),
                row.iter().map(|p| p.height() + 4).max().unwrap_or(4) + header,
            )
        })
        .collect();
    let width = rows.iter().map(|row| row.0).max().unwrap_or(0);
    let height = rows.iter().map(|row| row.1).sum();
    let mut sheet = RgbImage::from_pixel(width, height, Rgb([230, 230, 230]));
    // Three-by-five digit glyphs, scaled for legibility, drawn outside photo content.
    const DIGITS: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 2, 2, 2],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    for (index, photo) in fitted.iter().enumerate() {
        let row = index / cols as usize;
        let row_start = row * cols as usize;
        let x = fitted[row_start..index]
            .iter()
            .map(|p| p.width() + 4)
            .sum::<u32>();
        let y = rows[..row].iter().map(|r| r.1).sum::<u32>();
        let panel_width = photo.width() + 4;
        let panel_height = rows[row].1 - header;
        for dy in 0..header {
            for dx in 0..panel_width {
                sheet.put_pixel(x + dx, y + dy, Rgb([30, 30, 30]));
            }
        }
        for (glyph_row, bits) in DIGITS[index + 1].iter().enumerate() {
            for col in 0..3 {
                if bits & (1 << (2 - col)) != 0 {
                    for dy in 0..3 {
                        for dx in 0..3 {
                            if 7 + col * 3 + dx < panel_width {
                                sheet.put_pixel(
                                    x + 7 + col * 3 + dx,
                                    y + 2 + glyph_row as u32 * 3 + dy,
                                    Rgb([255, 255, 255]),
                                );
                            }
                        }
                    }
                }
            }
        }
        let top = y + header + (panel_height - photo.height()) / 2;
        imageops::replace(&mut sheet, photo, i64::from(x + 2), i64::from(top));
    }
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 85).encode_image(&sheet)?;
    Ok(Some((STANDARD.encode(bytes), width, height)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_contact_sheet_preserves_every_distinct_panel() {
        use image::{codecs::jpeg::JpegEncoder, Rgb, RgbImage};
        let photo = |rgb: [u8; 3], width: u32, height: u32| {
            let mut jpeg_bytes = Vec::new();
            JpegEncoder::new_with_quality(&mut jpeg_bytes, 90)
                .encode_image(&RgbImage::from_pixel(width, height, Rgb(rgb)))
                .unwrap();
            PreparedImage {
                jpeg_bytes,
                original_width: width,
                original_height: height,
                processed_width: width,
                processed_height: height,
            }
        };
        let red = || photo([220, 10, 10], 384, 192);
        let prepared = [
            red(),
            photo([10, 220, 10], 192, 384),
            red(),
            photo([10, 10, 220], 384, 384),
        ];
        let (encoded, width, height) = contact_sheet(&prepared, 256).unwrap().unwrap();
        assert_eq!((width, height), (642, 276));
        let sheet = image::load_from_memory(&STANDARD.decode(encoded).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(sheet.dimensions(), (width, height));
        for (index, x) in [128, 321, 514].into_iter().enumerate() {
            let center = sheet.get_pixel(x, 148);
            for channel in 0..3 {
                assert!(if channel == index {
                    center[channel] > 190
                } else {
                    center[channel] < 35
                });
            }
        }
        // Portrait and landscape retain their full aspect ratio with padding.
        assert!(sheet.get_pixel(128, 25)[0] > 190);
        assert!(sheet.get_pixel(256, 148)[0] > 190);
        assert!(contact_sheet(&prepared[..1], 256).unwrap().is_none());
    }

    #[test]
    fn portrait_contact_sheet_removes_padding_without_downscaling_panels() {
        use image::{codecs::jpeg::JpegEncoder, Rgb, RgbImage};
        let photos: Vec<_> = (0..3)
            .map(|index| {
                let mut jpeg_bytes = Vec::new();
                JpegEncoder::new_with_quality(&mut jpeg_bytes, 90)
                    .encode_image(&RgbImage::from_pixel(
                        288,
                        384,
                        Rgb([index * 70 + 10, 20, 30]),
                    ))
                    .unwrap();
                PreparedImage {
                    jpeg_bytes,
                    original_width: 288,
                    original_height: 384,
                    processed_width: 288,
                    processed_height: 384,
                }
            })
            .collect();
        let (_, w, h) = contact_sheet(&photos, 256).unwrap().unwrap();
        assert_eq!((w, h), (579, 276));
        assert!(w * h < 768 * 276);
    }

    #[test]
    fn repeated_report_urls_keep_primary_first() {
        assert_eq!(
            distinct_urls(&["primary", "second", "primary", "third"]),
            vec!["primary", "second", "third"]
        );
    }

    #[test]
    fn identical_report_evidence_is_sent_once_but_distinct_views_are_retained() {
        let photo = |bytes: &[u8]| PreparedImage {
            jpeg_bytes: bytes.to_vec(),
            original_width: 512,
            original_height: 512,
            processed_width: 384,
            processed_height: 384,
        };
        let prepared = [
            photo(b"primary"),
            photo(b"another"),
            photo(b"primary"),
            photo(b"last"),
        ];
        assert_eq!(
            distinct_evidence(&prepared),
            vec![
                STANDARD.encode(b"primary"),
                STANDARD.encode(b"another"),
                STANDARD.encode(b"last")
            ]
        );
    }
}

fn history(value: Value) -> Value {
    if count(&value["SampleCount"]) == 0 {
        Value::Null
    } else {
        value
    }
}

fn count(value: &Value) -> u32 {
    value
        .as_u64()
        .and_then(|count| u32::try_from(count).ok())
        .unwrap_or_default()
}

async fn outbox(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    number: &str,
    attempt: i32,
    event: &str,
    status: &str,
) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO "dbo"."OutboxEvents" ("AggregateType","AggregateId","Transport","ChannelName","EventName","Payload","DeduplicationKey")
           VALUES ('REPORT',$1,'PUSHER',$2,$3,$4,$5)
           ON CONFLICT ("DeduplicationKey") WHERE "DeduplicationKey" IS NOT NULL DO NOTHING"#,
    ).bind(id).bind(format!("report-{id}")).bind(event)
        .bind(json!({"reportId":id.to_string(),"reportNo":number,"agentStatus":status}))
        .bind(format!("report:{id}:assessment:{attempt}:{}",status.to_lowercase()))
        .execute(&mut **tx).await?;
    Ok(())
}
