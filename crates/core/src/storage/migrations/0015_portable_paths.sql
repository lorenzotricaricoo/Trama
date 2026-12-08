-- Paths inside the library with `/` on every platform (#379), so a library written on
-- Windows opens on macOS and the other way round. Until now a path was stored with the
-- separator of the platform that wrote it: Windows stored `audio\<id>\me.wav`, which
-- macOS reads as one file name. The app now writes `/` and reads either; this rewrites
-- the paths already stored. See docs/architecture/data-model.md (The library folder).
--
-- Only relative library paths are rewritten: one that starts with `/` or `\`, or holds a
-- drive (`C:`), is not a path inside the library and is left as it is (the app refuses
-- to touch it). No file name Trama writes holds a `\` of its own.

UPDATE track SET audio_path = replace(audio_path, '\', '/')
WHERE instr(audio_path, '\') > 0
  AND substr(audio_path, 1, 1) NOT IN ('/', '\')
  AND instr(audio_path, ':') = 0;

UPDATE track SET timing_path = replace(timing_path, '\', '/')
WHERE timing_path IS NOT NULL
  AND instr(timing_path, '\') > 0
  AND substr(timing_path, 1, 1) NOT IN ('/', '\')
  AND instr(timing_path, ':') = 0;

-- The audio of purged meetings waiting to be deleted: a JSON list of paths relative to
-- the library, in a setting. Each element is rewritten the same way, in its order.
UPDATE setting SET value = (
    SELECT json_group_array(path) FROM (
        SELECT CASE
            WHEN e.type = 'text'
             AND instr(e.value, '\') > 0
             AND substr(e.value, 1, 1) NOT IN ('/', '\')
             AND instr(e.value, ':') = 0
            THEN replace(e.value, '\', '/')
            ELSE e.value
        END AS path
        FROM json_each(setting.value) AS e
        ORDER BY e.key
    )
)
WHERE key = 'trash.pending_audio'
  AND json_valid(value)
  AND json_type(value) = 'array'
  AND instr(value, '\') > 0;
