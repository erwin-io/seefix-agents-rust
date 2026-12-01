SELECT to_jsonb(source) FROM (
    SELECT
        wo."Status" AS "WorkOrderStatus",
        wo."RouteType",
        wo."ExecutionType",
        wo."AssignedPartyName",
        wo."ResponsibleLeadUserId",
        wo."ResponsibleLeadName",
        wo."ResponsibleLeadContact",
        wo."ResponsibleLeadEmail",
        wo."AssignedAt",
        wo."PlannedStartAt",
        wo."Deadline",
        wo."PlannedDurationDays",
        wo."PlannedCrewSize",
        wo."PlannedLaborHours",
        wo."SafetyRequirements" AS "WorkOrderSafetyRequirements",
        wo."ProcurementReferenceNo",
        mr."Status" AS "MaintenanceRequestStatus",
        mr."AuthorizedBy",
        mr."AuthorizedAt",
        mr."RequiredService",
        mr."SafetyRequirements" AS "RequestSafetyRequirements",
        mr."EstimatedLaborHoursMin",
        mr."EstimatedLaborHoursMax",
        mr."EstimatedManpowerMin",
        mr."EstimatedManpowerMax",
        mr."EstimatedDurationDaysMin",
        mr."EstimatedDurationDaysMax",
        r."AgentStatus" AS "ReportAgentStatus",
        r."ScopeDecision",
        rv."Status" AS "MaintenanceReviewStatus",
        rv."Decision" AS "MaintenanceReviewDecision",
        ph."Status" AS "ProcurementHandoffStatus",
        po."Id" AS "OutcomeId"
    FROM "dbo"."WorkOrders" wo
    INNER JOIN "dbo"."MaintenanceRequests" mr
        ON mr."Id"=wo."MaintenanceRequestId"
    INNER JOIN "dbo"."Reports" r
        ON r."Id"=wo."ReportId"
    INNER JOIN "dbo"."MaintenanceReviews" rv
        ON rv."Id"=wo."MaintenanceReviewId"
    LEFT JOIN "dbo"."ProcurementOutcomes" po
        ON po."Id"=wo."ProcurementOutcomeId"
    LEFT JOIN "dbo"."ProcurementHandoffs" ph
        ON ph."Id"=po."ProcurementHandoffId"
    WHERE wo."Id"= $1
    FOR UPDATE OF wo
) AS source
