SELECT to_jsonb(source) FROM (
    SELECT COUNT("ActualCrewSize")::INTEGER AS "SampleCount",
           AVG("ActualCrewSize") AS "AverageCrew",
           PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY "ActualCrewSize") AS "MedianCrew"
    FROM "dbo"."v_CompletedWorkOrderKnowledge"
    WHERE "EffectiveCategory" = $1 AND "ActualCrewSize" IS NOT NULL
) AS source
