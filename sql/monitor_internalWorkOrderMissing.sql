INSERT INTO "dbo"."WorkflowActionItems"
("EntityType","EntityId","ActionType","AssignedRole","Priority",
 "Title","Message")
SELECT
    'MAINTENANCE_REVIEW',rv."Id",'CREATE_INTERNAL_WORK_ORDER',
    'MAINTENANCE_STAFF','HIGH',
    'Internal Work Order creation required',
    'Maintenance Review routed this request INTERNAL, but no Work Order exists yet.'
FROM "dbo"."MaintenanceReviews" rv
INNER JOIN "dbo"."MaintenanceRequests" mr
    ON mr."Id"=rv."MaintenanceRequestId"
LEFT JOIN "dbo"."WorkOrders" wo
    ON wo."MaintenanceReviewId"=rv."Id"
WHERE rv."Status"='COMPLETED'
  AND rv."Decision"='INTERNAL'
  AND wo."Id" IS NULL
  AND NOT EXISTS
  (
    SELECT 1 FROM "dbo"."WorkflowActionItems" wai
    WHERE wai."EntityType"='MAINTENANCE_REVIEW'
      AND wai."EntityId"=rv."Id"
      AND wai."ActionType"='CREATE_INTERNAL_WORK_ORDER'
      AND wai."Status"='OPEN'
  )
