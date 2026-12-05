-- A repeat submission of an open issue is a duplicate candidate, not proof
-- of historical recurrence. Count previously resolved incidents only;
-- confirmed duplicate records are never a separate resolved incident.
SELECT COUNT(*)::integer
FROM "dbo"."Reports" r
WHERE r."Id" <> $1
  AND r."AgentStatus" = 'COMPLETED'
  AND r."ScopeDecision" = 'Facility Issue'
  AND COALESCE(r."FinalCategory", r."AiCategory") = $2
  AND r."CreatedAt" >= $3::timestamptz - make_interval(days => $4)
  AND r."CreatedAt" < $3
  AND r."Status" = 'RESOLVED'
  AND r."ResolvedAt" IS NOT NULL
  AND r."ResolvedAt" <= $3
  AND lower(r."Building") = lower($5)
  AND (NULLIF($6, '') IS NULL OR
       (lower(r."RoomOrArea") = lower($6)
        AND (NULLIF($7, '') IS NULL OR lower(COALESCE(r."Floor", '')) = lower($7))))
