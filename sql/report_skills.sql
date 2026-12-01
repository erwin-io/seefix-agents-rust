SELECT to_jsonb(source) FROM (
    SELECT s."Id" AS "SkillId", s."Name" AS "SkillName",
           csr."MinimumProficiencyLevel", csr."IsRequired", csr."IsLeadSkill", csr."Notes"
    FROM "dbo"."CategorySkillRequirements" csr
    INNER JOIN "dbo"."Skills" s ON s."Id" = csr."SkillId"
    WHERE csr."CategoryId" = $1 AND s."IsActive" = TRUE
    ORDER BY csr."IsLeadSkill" DESC, csr."IsRequired" DESC, s."Name"
) AS source
