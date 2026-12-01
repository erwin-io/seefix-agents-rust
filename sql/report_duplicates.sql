SELECT to_jsonb(source) FROM (
    SELECT r."Id", r."ReportNo",
        CASE
          WHEN $1::text IS NOT NULL AND r."RoomOrArea" IS NOT NULL
               AND LOWER(r."RoomOrArea") = LOWER($2::text) THEN 1.00
          WHEN $3::text IS NOT NULL AND r."Floor" IS NOT NULL
               AND LOWER(r."Floor") = LOWER($4::text) THEN 0.80
          ELSE 0.60
        END::NUMERIC AS "MatchScore",
        CASE
          WHEN $5::text IS NOT NULL AND r."RoomOrArea" IS NOT NULL
               AND LOWER(r."RoomOrArea") = LOWER($6::text)
            THEN 'Same building, room/area, and effective category.'
          WHEN $7::text IS NOT NULL AND r."Floor" IS NOT NULL
               AND LOWER(r."Floor") = LOWER($8::text)
            THEN 'Same building, floor, and effective category.'
          ELSE 'Same building and effective category.'
        END AS "MatchReason"
    FROM "dbo"."Reports" r
    WHERE r."Id" <> $9
      AND r."CreatedAt" >= $10 AND r."CreatedAt" <= $11
      AND r."AgentStatus" = 'COMPLETED'
      AND r."ScopeDecision" = 'Facility Issue'
      AND r."Status" NOT IN ('RESOLVED','CANCELLED','DUPLICATE')
      AND COALESCE(r."FinalCategory", r."AiCategory") = $12
      AND LOWER(r."Building") = LOWER($13)
    ORDER BY "MatchScore" DESC, r."CreatedAt" DESC
    LIMIT 10
) AS source
