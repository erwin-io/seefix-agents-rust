UPDATE "dbo"."Reports"
SET "AgentStatus"='COMPLETED', "AgentCompletedAt"=NOW(),
    "AgentNextRetryAt"=NULL, "AgentLastError"=NULL,
    "AnalysisStatus"=($3::jsonb #>> '{analysis_status}'), "ScopeDecision"=($3::jsonb #>> '{scope_validation,decision}'), "ScopeShouldAnalyze"=($3::jsonb #>> '{scope_validation,should_analyze}')::boolean,
    "AiCategory"=($3::jsonb #>> '{assessment,category}'), "AiSummary"=($3::jsonb #>> '{assessment,summary}'),
    "AiRawRecommendedUrgency"=($3::jsonb #>> '{policy,raw_urgency}'), "AiRecommendedUrgency"=($3::jsonb #>> '{policy,effective_urgency}'),
    "AiPolicyApplied"=COALESCE(($3::jsonb #>> '{policy,policy_applied}')::boolean,false), "AiPolicyVersion"=($3::jsonb #>> '{policy,policy_version}'), "AiPolicyReason"=($3::jsonb #>> '{policy,reason}'),
    "AiAnalysisCertainty"=($3::jsonb #>> '{assessment,analysis_certainty}'), "AiNeedsReview"=($3::jsonb #>> '{assessment,needs_review}')::boolean,
    "AiEstimatedMinHours"=($3::jsonb #>> '{assessment,estimated_min_hours}')::numeric, "AiEstimatedMaxHours"=($3::jsonb #>> '{assessment,estimated_max_hours}')::numeric,
    "RiskImmediateDanger"=COALESCE(($3::jsonb #>> '{assessment,risk_flags,immediate_danger}')::boolean,false), "RiskElectricalExposure"=COALESCE(($3::jsonb #>> '{assessment,risk_flags,electrical_exposure}')::boolean,false),
    "RiskFireOrSmokeIndicator"=COALESCE(($3::jsonb #>> '{assessment,risk_flags,fire_or_smoke_indicator}')::boolean,false), "RiskStructuralInstabilityIndicator"=COALESCE(($3::jsonb #>> '{assessment,risk_flags,structural_instability_indicator}')::boolean,false),
    "RiskActiveFlooding"=COALESCE(($3::jsonb #>> '{assessment,risk_flags,active_flooding}')::boolean,false), "RiskBlockedAccessOrExit"=COALESCE(($3::jsonb #>> '{assessment,risk_flags,blocked_access_or_exit}')::boolean,false),
    "RiskPublicAccessExposure"=COALESCE(($3::jsonb #>> '{assessment,risk_flags,public_access_exposure}')::boolean,false),
    "RecurrenceCount"=$4, "IsRecurring"=$5,
    "PriorityUrgencyPoints"=($3::jsonb #>> '{priority,urgency_points}')::integer, "PriorityRecurrencePoints"=($3::jsonb #>> '{priority,recurrence_points}')::integer,
    "PriorityVerificationPoints"=($3::jsonb #>> '{priority,verification_points}')::integer, "PriorityAgePoints"=($3::jsonb #>> '{priority,age_points}')::integer,
    "PriorityPublicExposurePoints"=($3::jsonb #>> '{priority,public_exposure_points}')::integer, "PriorityScore"=($3::jsonb #>> '{priority,total}')::integer,
    "AiProvider"=($3::jsonb #>> '{provider}'), "AiModelId"=($3::jsonb #>> '{model_id}'), "AiPromptVersion"=($3::jsonb #>> '{prompt_version}'),
    "OriginalWidth"=($3::jsonb #>> '{original_width}')::integer, "OriginalHeight"=($3::jsonb #>> '{original_height}')::integer,
    "ProcessedWidth"=($3::jsonb #>> '{processed_width}')::integer, "ProcessedHeight"=($3::jsonb #>> '{processed_height}')::integer,
    "AiProcessingTimeMs"=($3::jsonb #>> '{processing_time_ms}')::integer, "AssessmentJson"=$3
WHERE "Id"=$1 AND "AgentStatus"='PROCESSING'
  AND "Status"='SUBMITTED' AND "AgentAttemptCount"=$2
RETURNING "ReportNo", "AgentAttemptCount", "ReporterId", "AgentCompletedAt"
