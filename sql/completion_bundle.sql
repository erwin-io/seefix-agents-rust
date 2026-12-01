SELECT to_jsonb(bundle) FROM (
    SELECT wo."WorkOrderNo", wo."Status", wo."RepairNotes", wo."PlannedDurationDays", wo."ActualDurationDays",
           wo."PlannedCrewSize", wo."ActualCrewSize", wo."PlannedLaborHours", wo."ActualLaborHours",
           (SELECT "SecureUrl" FROM "dbo"."ReportImages"
            WHERE "ReportId"=wo."ReportId" ORDER BY "IsPrimary" DESC,"CreatedAt" ASC LIMIT 1) AS "OriginalImage",
           (SELECT jsonb_agg(images."SecureUrl" ORDER BY images."CreatedAt")
            FROM (SELECT "SecureUrl","CreatedAt" FROM "dbo"."WorkOrderImages"
                  WHERE "WorkOrderId"=wo."Id" AND "ImageType"='COMPLETION'
                  ORDER BY "CreatedAt" LIMIT 4) AS images) AS "CompletionImages",
           (SELECT jsonb_agg(to_jsonb(material) - 'CreatedAt' ORDER BY material."Stage",material."CreatedAt")
            FROM (SELECT "Stage","MaterialName","Unit","Quantity","Notes","CreatedAt"
                  FROM "dbo"."WorkOrderMaterials" WHERE "WorkOrderId"=wo."Id") AS material) AS "Materials"
    FROM "dbo"."WorkOrders" wo WHERE wo."Id"=$1
) AS bundle
