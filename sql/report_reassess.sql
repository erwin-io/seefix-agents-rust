UPDATE "dbo"."Reports"
SET "AgentAttemptCount"="AgentAttemptCount"+1, "AgentCompletedAt"=NOW(),
    "AgentLastError"=NULL,
    "AnalysisStatus"=($2::jsonb #>> '{analysis_status}'), "ScopeDecision"=($2::jsonb #>> '{scope_validation,decision}'), "ScopeShouldAnalyze"=($2::jsonb #>> '{scope_validation,should_analyze}')::boolean,
    "AiCategory"=($2::jsonb #>> '{assessment,category}'), "AiSummary"=($2::jsonb #>> '{assessment,summary}'),
    "AiRawRecommendedUrgency"=($2::jsonb #>> '{policy,raw_urgency}'), "AiRecommendedUrgency"=($2::jsonb #>> '{policy,effective_urgency}'),
    "AiPolicyApplied"=COALESCE(($2::jsonb #>> '{policy,policy_applied}')::boolean,false), "AiPolicyVersion"=($2::jsonb #>> '{policy,policy_version}'), "AiPolicyReason"=($2::jsonb #>> '{policy,reason}'),
    "AiAnalysisCertainty"=($2::jsonb #>> '{assessment,analysis_certainty}'), "AiNeedsReview"=($2::jsonb #>> '{assessment,needs_review}')::boolean,
    "AiEstimatedMinHours"=($2::jsonb #>> '{assessment,estimated_min_hours}')::numeric, "AiEstimatedMaxHours"=($2::jsonb #>> '{assessment,estimated_max_hours}')::numeric,
    "RiskImmediateDanger"=COALESCE(($2::jsonb #>> '{assessment,risk_flags,immediate_danger}')::boolean,false), "RiskElectricalExposure"=COALESCE(($2::jsonb #>> '{assessment,risk_flags,electrical_exposure}')::boolean,false),
    "RiskFireOrSmokeIndicator"=COALESCE(($2::jsonb #>> '{assessment,risk_flags,fire_or_smoke_indicator}')::boolean,false), "RiskStructuralInstabilityIndicator"=COALESCE(($2::jsonb #>> '{assessment,risk_flags,structural_instability_indicator}')::boolean,false),
    "RiskActiveFlooding"=COALESCE(($2::jsonb #>> '{assessment,risk_flags,active_flooding}')::boolean,false), "RiskBlockedAccessOrExit"=COALESCE(($2::jsonb #>> '{assessment,risk_flags,blocked_access_or_exit}')::boolean,false),
    "RiskPublicAccessExposure"=COALESCE(($2::jsonb #>> '{assessment,risk_flags,public_access_exposure}')::boolean,false),
    "RecurrenceCount"=$3, "IsRecurring"=$4,
    "PriorityUrgencyPoints"=($2::jsonb #>> '{priority,urgency_points}')::integer, "PriorityRecurrencePoints"=($2::jsonb #>> '{priority,recurrence_points}')::integer,
    "PriorityVerificationPoints"=($2::jsonb #>> '{priority,verification_points}')::integer, "PriorityAgePoints"=($2::jsonb #>> '{priority,age_points}')::integer,
    "PriorityPublicExposurePoints"=($2::jsonb #>> '{priority,public_exposure_points}')::integer, "PriorityScore"=($2::jsonb #>> '{priority,total}')::integer,
    "AiProvider"=($2::jsonb #>> '{provider}'), "AiModelId"=($2::jsonb #>> '{model_id}'), "AiPromptVersion"=($2::jsonb #>> '{prompt_version}'),
    "OriginalWidth"=($2::jsonb #>> '{original_width}')::integer, "OriginalHeight"=($2::jsonb #>> '{original_height}')::integer,
    "ProcessedWidth"=($2::jsonb #>> '{processed_width}')::integer, "ProcessedHeight"=($2::jsonb #>> '{processed_height}')::integer,
    "AiProcessingTimeMs"=($2::jsonb #>> '{processing_time_ms}')::integer, "AssessmentJson"=$2
WHERE "Id"=$1 AND "AgentStatus"='COMPLETED'
  AND "Status"='PENDING_REVIEW'
RETURNING "ReportNo", "AgentAttemptCount", "ReporterId", "AgentCompletedAt"
