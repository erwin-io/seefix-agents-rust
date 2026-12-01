SELECT to_jsonb(source) FROM (
    SELECT m."Id" AS "MaterialId", m."Name", m."Unit",
           cmr."DefaultQtyMin", cmr."DefaultQtyMax", cmr."IsCommon", cmr."Notes"
    FROM "dbo"."CategoryMaterialReferences" cmr
    INNER JOIN "dbo"."Materials" m ON m."Id" = cmr."MaterialId"
    WHERE cmr."CategoryId" = $1 AND m."IsActive" = TRUE
    ORDER BY cmr."IsCommon" DESC, m."Name"
) AS source
