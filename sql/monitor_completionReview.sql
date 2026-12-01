INSERT INTO "dbo"."WorkflowActionItems"
("EntityType","EntityId","ActionType","AssignedRole","Priority",
 "Title","Message")
SELECT
    'WORK_ORDER',wo."Id",'REVIEW_COMPLETION',
    'MAINTENANCE_SUPERVISOR','HIGH',
    'Completion requires Maintenance Supervisor review',
    'Completion was submitted; AI assistance does not close the Work Order.'
FROM "dbo"."WorkOrders" wo
WHERE wo."Status"='COMPLETION_SUBMITTED'
  AND NOT EXISTS
  (
    SELECT 1 FROM "dbo"."WorkflowActionItems" wai
    WHERE wai."EntityType"='WORK_ORDER'
      AND wai."EntityId"=wo."Id"
      AND wai."ActionType"='REVIEW_COMPLETION'
      AND wai."Status"='OPEN'
  )
