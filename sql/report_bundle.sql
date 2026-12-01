SELECT to_jsonb(source) FROM (
    SELECT r."ReportNo",r."Description",r."Notes",r."Building",r."Floor",r."RoomOrArea",
    r."GpsLat",r."GpsLng",r."VerificationCount",r."AssessmentJson",r."AgentStatus",r."Status",
    GREATEST(0,EXTRACT(EPOCH FROM now()-r."CreatedAt")/86400) AS "AgeDays",r."CreatedAt",
    (SELECT "SecureUrl" FROM "dbo"."ReportImages" WHERE "ReportId"=r."Id"
     ORDER BY "IsPrimary" DESC,"CreatedAt" LIMIT 1) AS "Image"
    FROM "dbo"."Reports" r WHERE r."Id"=$1
) AS source
