SELECT to_jsonb(source) FROM (
    SELECT
        rv."Id" AS "MaintenanceReviewId",
        rv."Status" AS "MaintenanceReviewStatus",
        rv."Decision" AS "MaintenanceReviewDecision",
        mr."Id" AS "MaintenanceRequestId",
        mr."ReportId",
        mr."Status" AS "MaintenanceRequestStatus",
        mr."AuthorizedBy",
        mr."AuthorizedAt",
        mr."RequiredService",
        mr."ScopeOfWork",
        mr."SafetyRequirements",
        mr."EstimatedLaborHoursMin",
        mr."EstimatedLaborHoursMax",
        mr."EstimatedManpowerMin",
        mr."EstimatedManpowerMax",
        mr."EstimatedDurationDaysMin",
        mr."EstimatedDurationDaysMax",
        mr."TargetStartAt",
        mr."DesiredCompletionAt",
        r."AgentStatus" AS "ReportAgentStatus",
        r."ScopeDecision"
    FROM "dbo"."MaintenanceReviews" rv
    INNER JOIN "dbo"."MaintenanceRequests" mr
        ON mr."Id"=rv."MaintenanceRequestId"
    INNER JOIN "dbo"."Reports" r
        ON r."Id"=rv."ReportId"
    WHERE rv."Id"= $1
) AS source
