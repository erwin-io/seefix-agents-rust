SELECT to_jsonb(source) FROM (
    SELECT wom."MaterialName", wom."Unit", COUNT(*)::INTEGER AS "UseCount",
           AVG(wom."Quantity") FILTER (WHERE wom."Quantity" IS NOT NULL) AS "AverageQuantity",
           PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY wom."Quantity")
             FILTER (WHERE wom."Quantity" IS NOT NULL) AS "MedianQuantity"
    FROM "dbo"."WorkOrderMaterials" wom
    INNER JOIN "dbo"."WorkOrders" wo ON wo."Id" = wom."WorkOrderId"
    INNER JOIN "dbo"."Reports" r ON r."Id" = wo."ReportId"
    WHERE wo."Status" = 'COMPLETED'
      AND wom."Stage" = 'ACTUAL'
      AND COALESCE(r."FinalCategory", r."AiCategory") = $1
    GROUP BY wom."MaterialName", wom."Unit"
    ORDER BY COUNT(*) DESC, wom."MaterialName"
    LIMIT 12
) AS source
