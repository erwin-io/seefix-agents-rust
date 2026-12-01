INSERT INTO "dbo"."WorkflowActionItems"
("EntityType","EntityId","ActionType","AssignedRole","Priority",
 "Title","Message","DueAt")
SELECT
    'WORK_ORDER',wo."Id",'CHECK_DELAYED_START',
    'MAINTENANCE_SUPERVISOR','HIGH',
    'Assigned Work Order has not started',
    'Planned start has passed and StartedAt is still empty.',
    wo."PlannedStartAt"
FROM "dbo"."WorkOrders" wo
WHERE wo."Status"='ASSIGNED'
  AND wo."StartedAt" IS NULL
  AND wo."PlannedStartAt" IS NOT NULL
  AND wo."PlannedStartAt" < NOW()
  AND NOT EXISTS
  (
    SELECT 1 FROM "dbo"."WorkflowActionItems" wai
    WHERE wai."EntityType"='WORK_ORDER'
      AND wai."EntityId"=wo."Id"
      AND wai."ActionType"='CHECK_DELAYED_START'
      AND wai."Status"='OPEN'
  )
