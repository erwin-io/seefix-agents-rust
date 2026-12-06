-- Advisory public summaries only. Never feed untrusted retrieved text into the
-- assessment prompt, priority policy, capability approval or safety gates.
WITH terms AS (
 SELECT DISTINCT plainto_tsquery('english', word) AS q
 FROM regexp_split_to_table(left($1::text, 240), '[^[:alnum:]]+') AS word
 WHERE length(word)>=4
 LIMIT 16
), matches AS (
 SELECT k."DocumentId", k."Ordinal", sum(ts_rank_cd(k."SearchVector",t.q)) AS rank
 FROM terms t JOIN dbo."V3KnowledgeChunks" k ON k."SearchVector" @@ t.q
 JOIN dbo."V3KnowledgeDocuments" d ON d."Id"=k."DocumentId"
 WHERE d."RevokedAt" IS NULL AND d."ContentKind"='PUBLIC_SUMMARY'
 GROUP BY k."DocumentId",k."Ordinal" ORDER BY rank DESC,k."DocumentId",k."Ordinal" LIMIT 3
)
SELECT COALESCE(jsonb_agg(jsonb_build_object('source_id',d."SourceKey",'version',d."Version",
 'title',d."Title",'publisher',d."Publisher",'url',d."SourceUrl",'ordinal',m."Ordinal",
 'advisory_only',true) ORDER BY m.rank DESC,m."DocumentId",m."Ordinal"),'[]'::jsonb)
FROM matches m JOIN dbo."V3KnowledgeDocuments" d ON d."Id"=m."DocumentId";
