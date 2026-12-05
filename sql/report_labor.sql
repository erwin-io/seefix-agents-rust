SELECT to_jsonb(source) FROM (
    SELECT COUNT("ActualLaborHours")::INTEGER AS "SampleCount",
           PERCENTILE_CONT(0.25) WITHIN GROUP (ORDER BY "ActualLaborHours") AS "LowerLaborHours",
           PERCENTILE_CONT(0.75) WITHIN GROUP (ORDER BY "ActualLaborHours") AS "UpperLaborHours"
    FROM "dbo"."v_CompletedWorkOrderKnowledge"
    WHERE "EffectiveCategory" = $1 AND "ActualLaborHours" > 0
) AS source
