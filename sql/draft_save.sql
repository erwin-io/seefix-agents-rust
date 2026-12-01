INSERT INTO "dbo"."MaintenanceRequests"
("ReportId","Status","EffectiveCategory","EffectiveUrgency","RequiredService","RequiredCapability",
 "ScopeOfWork","SafetyRequirements","PreliminaryMaterialsNotes","EstimatedLaborHoursMin","EstimatedLaborHoursMax",
 "EstimatedManpowerMin","EstimatedManpowerMax","EstimatedDurationDaysMin","EstimatedDurationDaysMax",
 "AgentGenerated","AgentGeneratedAt","AgentModelId","AgentPromptVersion","AgentRecommendationJson","KnowledgeSnapshotJson")
VALUES ($1,'DRAFT',$2::jsonb->>'category',$2->>'urgency',$2->>'required_service',$2->>'required_capability',
 $2->>'scope_of_work',$2->>'safety_requirements',$2->>'material_notes',
 ($2->>'min_hours')::numeric,($2->>'max_hours')::numeric,($2->>'estimated_manpower_min')::integer,
 ($2->>'estimated_manpower_max')::integer,($2->>'estimated_duration_days_min')::numeric,
 ($2->>'estimated_duration_days_max')::numeric,true,now(),$2->>'model_id',$2->>'prompt_version',$2->'recommendation',$2->'knowledge')
ON CONFLICT ("ReportId") DO UPDATE SET
 "EffectiveCategory"=excluded."EffectiveCategory","EffectiveUrgency"=excluded."EffectiveUrgency",
 "RequiredService"=excluded."RequiredService","RequiredCapability"=excluded."RequiredCapability",
 "ScopeOfWork"=excluded."ScopeOfWork","SafetyRequirements"=excluded."SafetyRequirements",
 "PreliminaryMaterialsNotes"=excluded."PreliminaryMaterialsNotes","EstimatedLaborHoursMin"=excluded."EstimatedLaborHoursMin",
 "EstimatedLaborHoursMax"=excluded."EstimatedLaborHoursMax","EstimatedManpowerMin"=excluded."EstimatedManpowerMin",
 "EstimatedManpowerMax"=excluded."EstimatedManpowerMax","EstimatedDurationDaysMin"=excluded."EstimatedDurationDaysMin",
 "EstimatedDurationDaysMax"=excluded."EstimatedDurationDaysMax","AgentGenerated"=true,"AgentGeneratedAt"=now(),
 "AgentModelId"=excluded."AgentModelId","AgentPromptVersion"=excluded."AgentPromptVersion",
 "AgentRecommendationJson"=excluded."AgentRecommendationJson","KnowledgeSnapshotJson"=excluded."KnowledgeSnapshotJson"
WHERE "dbo"."MaintenanceRequests"."Status"='DRAFT'
RETURNING "Id","RequestNo","Status"
