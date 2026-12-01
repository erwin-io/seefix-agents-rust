SELECT to_jsonb(source) FROM (
    SELECT "Id", "Code", "Name", "Description", "DefaultUrgency",
           "UrgencyGuidance", "DefaultMinHours", "DefaultMaxHours",
           "DefaultRequiredService", "DefaultRequiredCapability",
           "SafetyGuidance", "PreferredTrade", "RequiresMaintenanceReview"
    FROM "dbo"."DamageCategories"
    WHERE "Name" = $1 AND "IsActive" = TRUE
) AS source
