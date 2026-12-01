INSERT INTO "dbo"."WorkflowActionItems"
("EntityType","EntityId","ActionType","AssignedRole","Priority",
 "Title","Message","DueAt")
SELECT
    'PROCUREMENT_CLARIFICATION',pc."Id",
    'ANSWER_PROCUREMENT_CLARIFICATION',
    'MAINTENANCE_SUPERVISOR','HIGH',
    'Procurement clarification requires response',
    pc."Question",
    pc."AskedAt" + INTERVAL '24 hours'
FROM "dbo"."ProcurementClarifications" pc
WHERE pc."Status"='OPEN'
  AND NOT EXISTS
  (
    SELECT 1 FROM "dbo"."WorkflowActionItems" wai
    WHERE wai."EntityType"='PROCUREMENT_CLARIFICATION'
      AND wai."EntityId"=pc."Id"
      AND wai."ActionType"='ANSWER_PROCUREMENT_CLARIFICATION'
      AND wai."Status"='OPEN'
  )
