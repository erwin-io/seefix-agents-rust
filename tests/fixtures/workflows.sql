CREATE SCHEMA dbo;
CREATE TABLE dbo."Reports" (
    "Id" uuid PRIMARY KEY, "ReportNo" text, "Building" text, "Description" text, "Floor" text, "RoomOrArea" text
);
CREATE TABLE dbo."MaintenanceRequests" (
    "Id" uuid PRIMARY KEY, "ReportId" uuid, "RequestNo" text, "Status" text,
    "AuthorizedBy" uuid, "AuthorizedAt" timestamptz,
    "EffectiveCategory" text, "EffectiveUrgency" text, "RequiredService" text,
    "RequiredCapability" text, "ScopeOfWork" text, "SafetyRequirements" text,
    "PreliminaryMaterialsNotes" text, "EstimatedLaborHoursMin" numeric,
    "EstimatedLaborHoursMax" numeric, "EstimatedManpowerMin" integer,
    "EstimatedManpowerMax" integer, "EstimatedDurationDaysMin" numeric,
    "EstimatedDurationDaysMax" numeric, "CurrentRevisionNo" integer
);
CREATE TABLE dbo."MaintenanceReviews" (
    "Id" uuid PRIMARY KEY, "MaintenanceRequestId" uuid, "Status" text,
    "Decision" text, "ReviewedBy" uuid, "ReviewedAt" timestamptz, "DecisionReason" text,
    "FinalCategory" text, "FinalUrgency" text
);
ALTER TABLE dbo."Reports" ADD COLUMN "FinalCategory" text, ADD COLUMN "AiCategory" text,
    ADD COLUMN "FinalUrgency" text, ADD COLUMN "AiRecommendedUrgency" text;
CREATE TABLE dbo."MaintenanceRequestSkills" (
    "MaintenanceRequestId" uuid, "SkillName" text, "MinimumProficiencyLevel" integer,
    "IsRequired" boolean, "IsLeadSkill" boolean, "Source" text, "Notes" text
);
CREATE TABLE dbo."MaintenanceRequestMaterials" (
    "MaintenanceRequestId" uuid, "MaterialName" text, "Unit" text, "QuantityMin" numeric,
    "QuantityMax" numeric, "IsPreliminary" boolean, "Source" text, "Notes" text
);
CREATE TABLE dbo."SystemSettings" ("Key" text PRIMARY KEY, "Value" jsonb);
CREATE TABLE dbo."WorkflowActionItems" (
    "EntityType" text, "EntityId" uuid, "ActionType" text, "AssignedRole" text,
    "Priority" text, "Title" text, "Message" text, "DueAt" timestamptz, "Status" text DEFAULT 'OPEN'
);
CREATE TABLE dbo."ProcurementHandoffs" (
    "Id" uuid PRIMARY KEY, "Status" text, "ExpectedResponseAt" timestamptz, "MaintenanceReviewId" uuid
);
CREATE TABLE dbo."ProcurementClarifications" (
    "Id" uuid PRIMARY KEY, "Status" text, "Question" text, "AskedAt" timestamptz
);
CREATE TABLE dbo."ProcurementOutcomes" ("ProcurementHandoffId" uuid);
CREATE TABLE dbo."WorkOrders" (
    "Id" uuid PRIMARY KEY, "MaintenanceReviewId" uuid, "Status" text,
    "PlannedStartAt" timestamptz, "StartedAt" timestamptz, "Deadline" timestamptz
);

INSERT INTO dbo."Reports" ("Id", "ReportNo", "Building")
    VALUES ('00000000-0000-4000-8000-000000000001','R-1','Test Building');
INSERT INTO dbo."MaintenanceRequests"
    ("Id","ReportId","RequestNo","Status","AuthorizedBy","AuthorizedAt",
     "EffectiveCategory","EffectiveUrgency","RequiredService","RequiredCapability","ScopeOfWork",
     "EstimatedLaborHoursMin","CurrentRevisionNo")
VALUES ('00000000-0000-4000-8000-000000000002','00000000-0000-4000-8000-000000000001',
        'MR-1','REVIEWED','00000000-0000-4000-8000-000000000005',NOW(),
        'Electrical or Fire','High','Electrical inspection','Qualified electrician','Inspect fixture',1.50,2);
INSERT INTO dbo."MaintenanceReviews"
    ("Id","MaintenanceRequestId","Status","Decision","ReviewedBy","ReviewedAt","DecisionReason")
VALUES ('00000000-0000-4000-8000-000000000003','00000000-0000-4000-8000-000000000002',
        'COMPLETED','PROCUREMENT','00000000-0000-4000-8000-000000000005',
        '2026-11-30 00:00:00+00','Fixture reason');
INSERT INTO dbo."MaintenanceRequestSkills" VALUES
    ('00000000-0000-4000-8000-000000000002','Helper',1,false,false,'AGENT',null),
    ('00000000-0000-4000-8000-000000000002','Electrician',3,true,true,'AGENT',null);
INSERT INTO dbo."MaintenanceRequestMaterials" VALUES
    ('00000000-0000-4000-8000-000000000002','Test fixture','piece',1.5,2,true,'AGENT',null);
INSERT INTO dbo."SystemSettings" VALUES ('ProcurementExpectedDays','5');
INSERT INTO dbo."ProcurementHandoffs" VALUES
    ('00000000-0000-4000-8000-000000000004','SUBMITTED',NOW() - INTERVAL '1 day', null);

ALTER TABLE dbo."Reports" ADD COLUMN "AgentStatus" text DEFAULT 'COMPLETED',
    ADD COLUMN "ScopeDecision" text DEFAULT 'Facility Issue';
ALTER TABLE dbo."MaintenanceRequests" ADD COLUMN "TargetStartAt" timestamptz,
    ADD COLUMN "DesiredCompletionAt" timestamptz;
ALTER TABLE dbo."MaintenanceReviews" ADD COLUMN "ReportId" uuid;
ALTER TABLE dbo."ProcurementOutcomes" ADD COLUMN "Id" uuid, ADD COLUMN "MaintenanceRequestId" uuid,
    ADD COLUMN "ExecutionType" text, ADD COLUMN "AssignedPartyName" text,
    ADD COLUMN "ResponsibleLeadUserId" uuid, ADD COLUMN "ResponsibleLeadName" text,
    ADD COLUMN "ResponsibleLeadContact" text, ADD COLUMN "ResponsibleLeadEmail" text,
    ADD COLUMN "PlannedStartAt" timestamptz, ADD COLUMN "PlannedDeadlineAt" timestamptz,
    ADD COLUMN "ProcurementReferenceNo" text, ADD COLUMN "PlannedCrewSize" integer,
    ADD COLUMN "AgreedDurationDays" numeric;
ALTER TABLE dbo."WorkOrders" ADD COLUMN "ReportId" uuid, ADD COLUMN "MaintenanceRequestId" uuid,
    ADD COLUMN "ProcurementOutcomeId" uuid, ADD COLUMN "RouteType" text,
    ADD COLUMN "ExecutionType" text, ADD COLUMN "AssignedPartyName" text,
    ADD COLUMN "ResponsibleLeadUserId" uuid, ADD COLUMN "ResponsibleLeadName" text,
    ADD COLUMN "ResponsibleLeadContact" text, ADD COLUMN "ResponsibleLeadEmail" text,
    ADD COLUMN "AssignedAt" timestamptz, ADD COLUMN "PlannedDurationDays" numeric,
    ADD COLUMN "PlannedCrewSize" integer, ADD COLUMN "PlannedLaborHours" numeric,
    ADD COLUMN "SafetyRequirements" text, ADD COLUMN "ProcurementReferenceNo" text,
    ADD COLUMN "PlanningVarianceJson" jsonb;
CREATE TABLE dbo."OutboxEvents" (
    "AggregateType" text, "AggregateId" uuid, "Transport" text,
    "EventName" text, "Payload" jsonb, "DeduplicationKey" text
);
CREATE UNIQUE INDEX ON dbo."OutboxEvents" ("DeduplicationKey") WHERE "DeduplicationKey" IS NOT NULL;

UPDATE dbo."MaintenanceReviews" SET "ReportId"='00000000-0000-4000-8000-000000000001';
UPDATE dbo."MaintenanceRequests" SET "EstimatedDurationDaysMin"=1, "EstimatedDurationDaysMax"=3,
    "SafetyRequirements"='Isolate supply first';
INSERT INTO dbo."ProcurementHandoffs" VALUES
    ('00000000-0000-4000-8000-000000000006','COMPLETED',null,'00000000-0000-4000-8000-000000000003');
INSERT INTO dbo."ProcurementOutcomes"
    ("Id","ProcurementHandoffId","MaintenanceRequestId","ExecutionType","AssignedPartyName",
     "ResponsibleLeadName","PlannedStartAt","PlannedDeadlineAt","PlannedCrewSize","AgreedDurationDays")
VALUES ('00000000-0000-4000-8000-000000000007','00000000-0000-4000-8000-000000000006',
        '00000000-0000-4000-8000-000000000002','CONTRACTOR','Fixture Contractor',
        'Fixture Lead','2026-11-30T00:00:00.123000Z','2026-12-06T00:00:00Z',2,4);
INSERT INTO dbo."WorkOrders"
    ("Id","MaintenanceReviewId","Status","ReportId","MaintenanceRequestId","ProcurementOutcomeId",
     "RouteType","ExecutionType","SafetyRequirements","PlannedDurationDays")
VALUES ('00000000-0000-4000-8000-000000000008','00000000-0000-4000-8000-000000000003',
        'PENDING_ASSIGNMENT','00000000-0000-4000-8000-000000000001',
        '00000000-0000-4000-8000-000000000002','00000000-0000-4000-8000-000000000007',
        'PROCUREMENT','CONTRACTOR','Isolate supply first',4);

ALTER TABLE dbo."Reports" ADD COLUMN "AssessmentJson" jsonb, ADD COLUMN "AiSummary" text;
ALTER TABLE dbo."ProcurementHandoffs" ADD COLUMN "HandoffNo" text DEFAULT 'PH-1',
    ADD COLUMN "MaintenanceRequestId" uuid;
UPDATE dbo."ProcurementHandoffs" SET "MaintenanceRequestId"='00000000-0000-4000-8000-000000000002';
ALTER TABLE dbo."ProcurementClarifications" ADD COLUMN "ProcurementHandoffId" uuid,
    ADD COLUMN "AiResponseDraft" text, ADD COLUMN "AiDraftJson" jsonb;
INSERT INTO dbo."ProcurementClarifications" ("Id","Status","Question","AskedAt","ProcurementHandoffId")
VALUES ('00000000-0000-4000-8000-000000000009','OPEN','Does the recorded scope include rewiring?',
        '2026-11-30T00:00:00Z','00000000-0000-4000-8000-000000000006');

ALTER TABLE dbo."WorkOrders" ADD COLUMN "WorkOrderNo" varchar DEFAULT 'WO-1',
    ADD COLUMN "CreatedAt" timestamptz DEFAULT now(), ADD COLUMN "UpdatedAt" timestamptz DEFAULT now(),
    ADD COLUMN "CompletionSubmittedAt" timestamptz, ADD COLUMN "CompletionAgentStatus" text DEFAULT 'NOT_REQUESTED',
    ADD COLUMN "CompletionAgentAttemptCount" integer DEFAULT 0,
    ADD COLUMN "CompletionAgentClaimedAt" timestamptz, ADD COLUMN "CompletionAgentClaimedBy" text,
    ADD COLUMN "CompletionAgentStartedAt" timestamptz, ADD COLUMN "CompletionAgentCompletedAt" timestamptz,
    ADD COLUMN "CompletionAgentLastError" text, ADD COLUMN "CompletionVisualResult" text,
    ADD COLUMN "CompletionAssessmentJson" jsonb, ADD COLUMN "CompletionAiProvider" text,
    ADD COLUMN "CompletionAiModelId" text, ADD COLUMN "CompletionAiPromptVersion" text,
    ADD COLUMN "CompletionAiProcessingTimeMs" integer, ADD COLUMN "RepairNotes" text,
    ADD COLUMN "ActualDurationDays" numeric, ADD COLUMN "ActualCrewSize" integer, ADD COLUMN "ActualLaborHours" numeric;
ALTER TABLE dbo."OutboxEvents" ADD COLUMN "ChannelName" text;
CREATE TABLE dbo."Users" ("Id" uuid PRIMARY KEY, "Role" text, "IsActive" boolean);
CREATE TABLE dbo."Notifications" (
    "UserId" uuid, "Type" text, "Title" text, "Message" text, "EntityType" text, "EntityId" uuid, "Payload" jsonb
);
CREATE TABLE dbo."ReportImages" ("ReportId" uuid,"SecureUrl" text,"IsPrimary" boolean,"CreatedAt" timestamptz);
CREATE TABLE dbo."WorkOrderImages" ("WorkOrderId" uuid,"SecureUrl" text,"ImageType" text,"CreatedAt" timestamptz);
CREATE TABLE dbo."WorkOrderMaterials" (
    "WorkOrderId" uuid,"Stage" text,"MaterialName" text,"Unit" text,"Quantity" numeric,"Notes" text,"CreatedAt" timestamptz
);
INSERT INTO dbo."Users" VALUES ('00000000-0000-4000-8000-000000000005','MAINTENANCE_SUPERVISOR',true);

CREATE OR REPLACE FUNCTION "dbo"."ClaimNextPendingCompletionWorkOrder"
(
    p_worker_name TEXT
)
RETURNS TABLE
(
    "Id" UUID,
    "WorkOrderNo" VARCHAR,
    "CompletionAgentAttemptCount" INTEGER
)
LANGUAGE plpgsql
AS $$
BEGIN
    RETURN QUERY
    WITH candidate AS
    (
        SELECT wo."Id"
        FROM "dbo"."WorkOrders" wo
        WHERE wo."CompletionAgentStatus" = 'PENDING'
        ORDER BY wo."CompletionSubmittedAt" ASC NULLS LAST,
                 wo."CreatedAt" ASC
        LIMIT 1
        FOR UPDATE SKIP LOCKED
    )
    UPDATE "dbo"."WorkOrders" wo
    SET
        "CompletionAgentStatus" = 'PROCESSING',
        "CompletionAgentClaimedAt" = NOW(),
        "CompletionAgentClaimedBy" = p_worker_name,
        "CompletionAgentStartedAt" = NOW(),
        "CompletionAgentCompletedAt" = NULL,
        "CompletionAgentAttemptCount" =
            wo."CompletionAgentAttemptCount" + 1,
        "CompletionAgentLastError" = NULL
    FROM candidate c
    WHERE wo."Id" = c."Id"
    RETURNING
        wo."Id",
        wo."WorkOrderNo",
        wo."CompletionAgentAttemptCount";
END;
$$;

CREATE OR REPLACE FUNCTION "dbo"."RequeueStaleCompletionAgentWorkOrders"
(
    p_stale_minutes INTEGER
)
RETURNS INTEGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_count INTEGER;
BEGIN
    UPDATE "dbo"."WorkOrders"
    SET
        "CompletionAgentStatus" = 'PENDING',
        "CompletionAgentClaimedAt" = NULL,
        "CompletionAgentClaimedBy" = NULL,
        "CompletionAgentStartedAt" = NULL,
        "CompletionAgentLastError" =
            COALESCE("CompletionAgentLastError" || E'\n', '') ||
            'Automatically requeued after stale completion-Agent claim.'
    WHERE "CompletionAgentStatus" = 'PROCESSING'
      AND COALESCE
          (
              "CompletionAgentStartedAt",
              "CompletionAgentClaimedAt",
              "UpdatedAt"
          )
          < NOW() - make_interval(mins => GREATEST(p_stale_minutes, 1));

    GET DIAGNOSTICS v_count = ROW_COUNT;
    RETURN v_count;
END;
$$;
