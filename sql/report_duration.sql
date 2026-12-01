SELECT to_jsonb(source) FROM (
    SELECT COUNT("ObservedElapsedHours")::INTEGER AS "SampleCount",
           AVG("ObservedElapsedHours") AS "AverageHours",
           PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY "ObservedElapsedHours") AS "MedianHours"
    FROM "dbo"."v_CompletedWorkOrderKnowledge"
    WHERE "EffectiveCategory" = $1 AND "ObservedElapsedHours" IS NOT NULL
) AS source
