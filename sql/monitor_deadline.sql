INSERT INTO "dbo"."WorkflowActionItems"
("EntityType","EntityId","ActionType","AssignedRole","Priority",
 "Title","Message","DueAt")
SELECT
    'WORK_ORDER',wo."Id",'CHECK_WORK_ORDER_DEADLINE',
    'MAINTENANCE_SUPERVISOR',
    CASE WHEN wo."Deadline" < NOW() THEN 'HIGH' ELSE 'NORMAL' END,
    'Work Order deadline review',
    CASE
        WHEN wo."Deadline" < NOW() THEN 'Work Order deadline has passed.'
        ELSE 'Work Order deadline is approaching.'
    END,
    wo."Deadline"
FROM "dbo"."WorkOrders" wo
WHERE wo."Status" IN
    ('ASSIGNED','IN_PROGRESS','PENDING_PARTS','ON_HOLD','REWORK_REQUIRED')
  AND wo."Deadline" IS NOT NULL
  AND wo."Deadline" <= NOW() + INTERVAL '24 hours'
  AND NOT EXISTS
  (
    SELECT 1 FROM "dbo"."WorkflowActionItems" wai
    WHERE wai."EntityType"='WORK_ORDER'
      AND wai."EntityId"=wo."Id"
      AND wai."ActionType"='CHECK_WORK_ORDER_DEADLINE'
      AND wai."Status"='OPEN'
  )
