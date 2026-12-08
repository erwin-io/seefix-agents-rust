SELECT to_jsonb(bundle) FROM (
    SELECT wo."WorkOrderNo", wo."Status", wo."CompletionSubmittedAt",
           (SELECT count(*)::integer FROM "dbo"."ReportImages" WHERE "ReportId"=wo."ReportId") AS "OriginalImageCount", wo."RepairNotes", wo."PlannedDurationDays", wo."ActualDurationDays",
           wo."PlannedCrewSize", wo."ActualCrewSize", wo."PlannedLaborHours", wo."ActualLaborHours",
           (SELECT to_jsonb(m)->'AgentRecommendationJson'->'defectFindings'
            FROM "dbo"."MaintenanceRequests" m WHERE m."Id"=(to_jsonb(wo)->>'MaintenanceRequestId')::uuid) AS "OriginalDefectFindings",
           (SELECT jsonb_agg(i."SecureUrl" ORDER BY i."IsPrimary" DESC,i."CreatedAt",i."Id")
            FROM "dbo"."ReportImages" i WHERE i."ReportId"=wo."ReportId") AS "OriginalImages",
           (SELECT jsonb_agg(images."SecureUrl" ORDER BY images."CreatedAt")
            FROM (SELECT "SecureUrl","CreatedAt" FROM "dbo"."WorkOrderImages"
                  WHERE "WorkOrderId"=wo."Id" AND "ImageType"='COMPLETION' AND "CreatedAt">=wo."CompletionSubmittedAt"
                  ORDER BY "CreatedAt","Id" LIMIT 5) AS images) AS "CompletionImages",
           (SELECT jsonb_agg(to_jsonb(material) - 'CreatedAt' ORDER BY material."Stage",material."CreatedAt")
            FROM (SELECT "Stage","MaterialName","Unit","Quantity","Notes","CreatedAt"
                  FROM "dbo"."WorkOrderMaterials" WHERE "WorkOrderId"=wo."Id") AS material) AS "Materials"
    FROM "dbo"."WorkOrders" wo WHERE wo."Id"=$1
) AS bundle
