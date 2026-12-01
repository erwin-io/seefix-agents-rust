INSERT INTO "dbo"."WorkflowActionItems"
("EntityType","EntityId","ActionType","AssignedRole","Priority",
 "Title","Message")
SELECT
    'MAINTENANCE_REVIEW',rv."Id",'CREATE_PROCUREMENT_WORK_ORDER',
    'MAINTENANCE_STAFF','HIGH',
    'Procurement Work Order creation required',
    'Procurement is complete and an outcome exists, but no Work Order exists yet.'
FROM "dbo"."MaintenanceReviews" rv
INNER JOIN "dbo"."ProcurementHandoffs" ph
    ON ph."MaintenanceReviewId"=rv."Id"
   AND ph."Status"='COMPLETED'
INNER JOIN "dbo"."ProcurementOutcomes" po
    ON po."ProcurementHandoffId"=ph."Id"
LEFT JOIN "dbo"."WorkOrders" wo
    ON wo."MaintenanceReviewId"=rv."Id"
WHERE rv."Status"='COMPLETED'
  AND rv."Decision"='PROCUREMENT'
  AND wo."Id" IS NULL
  AND NOT EXISTS
  (
    SELECT 1 FROM "dbo"."WorkflowActionItems" wai
    WHERE wai."EntityType"='MAINTENANCE_REVIEW'
      AND wai."EntityId"=rv."Id"
      AND wai."ActionType"='CREATE_PROCUREMENT_WORK_ORDER'
      AND wai."Status"='OPEN'
  )
