SELECT to_jsonb(source) FROM (
    SELECT
        pc."Id" AS "ClarificationId",
        pc."Status" AS "ClarificationStatus",
        pc."Question",
        ph."Id" AS "HandoffId",
        ph."HandoffNo",
        ph."Status" AS "HandoffStatus",
        rv."Id" AS "MaintenanceReviewId",
        rv."Status" AS "MaintenanceReviewStatus",
        rv."Decision" AS "MaintenanceReviewDecision",
        mr."Id" AS "MaintenanceRequestId",
        mr."RequestNo",
        mr."RequiredService",
        mr."RequiredCapability",
        mr."ScopeOfWork",
        mr."SafetyRequirements",
        mr."EffectiveCategory",
        mr."EffectiveUrgency",
        r."Id" AS "ReportId",
        r."ReportNo",
        r."AiSummary",
        r."AssessmentJson",
        r."FinalCategory",
        r."FinalUrgency"
    FROM "dbo"."ProcurementClarifications" pc
    INNER JOIN "dbo"."ProcurementHandoffs" ph
        ON ph."Id"=pc."ProcurementHandoffId"
    INNER JOIN "dbo"."MaintenanceReviews" rv
        ON rv."Id"=ph."MaintenanceReviewId"
    INNER JOIN "dbo"."MaintenanceRequests" mr
        ON mr."Id"=ph."MaintenanceRequestId"
    INNER JOIN "dbo"."Reports" r
        ON r."Id"=mr."ReportId"
    WHERE pc."Id"= $1 AND ph."Id"= $2
) AS source
