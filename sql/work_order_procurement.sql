SELECT to_jsonb(source) FROM (
    SELECT
        po.*,
        ph."Status" AS "HandoffStatus",
        ph."MaintenanceReviewId",
        rv."Status" AS "MaintenanceReviewStatus",
        rv."Decision" AS "MaintenanceReviewDecision",
        mr."ReportId",
        mr."Id" AS "MaintenanceRequestId",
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
        r."AgentStatus" AS "ReportAgentStatus",
        r."ScopeDecision"
    FROM "dbo"."ProcurementOutcomes" po
    INNER JOIN "dbo"."ProcurementHandoffs" ph
        ON ph."Id"=po."ProcurementHandoffId"
    INNER JOIN "dbo"."MaintenanceReviews" rv
        ON rv."Id"=ph."MaintenanceReviewId"
    INNER JOIN "dbo"."MaintenanceRequests" mr
        ON mr."Id"=po."MaintenanceRequestId"
    INNER JOIN "dbo"."Reports" r
        ON r."Id"=mr."ReportId"
    WHERE po."Id"= $1
) AS source
