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
  -- Building-only matches do not identify the same physical issue.
  AND NULLIF(btrim($6::text), '') IS NOT NULL
  AND lower(btrim(r."RoomOrArea")) = lower(btrim($6::text))
  AND (NULLIF(btrim($7::text), '') IS NULL OR lower(btrim(COALESCE(r."Floor", ''))) = lower(btrim($7::text)))
