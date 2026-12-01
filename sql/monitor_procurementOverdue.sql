INSERT INTO "dbo"."WorkflowActionItems"
("EntityType","EntityId","ActionType","AssignedRole","Priority",
 "Title","Message","DueAt")
SELECT
    'PROCUREMENT_HANDOFF',ph."Id",'FOLLOW_UP_PROCUREMENT',
    'MAINTENANCE_SUPERVISOR','HIGH',
    'Procurement follow-up required',
    'The operational expected-response target has passed. Review/follow up; this is not a legal deadline.',
    ph."ExpectedResponseAt"
FROM "dbo"."ProcurementHandoffs" ph
WHERE ph."Status" NOT IN ('COMPLETED','CANCELLED')
  AND ph."ExpectedResponseAt" IS NOT NULL
  AND ph."ExpectedResponseAt" < NOW()
  AND NOT EXISTS
  (
    SELECT 1 FROM "dbo"."WorkflowActionItems" wai
    WHERE wai."EntityType"='PROCUREMENT_HANDOFF'
      AND wai."EntityId"=ph."Id"
      AND wai."ActionType"='FOLLOW_UP_PROCUREMENT'
      AND wai."Status"='OPEN'
  )
