-- Full-text search over the knowledge: project and person names and their other names,
-- and the text of items. Like the search over sources, it ignores case and accents and
-- is kept up to date by triggers. See docs/architecture/data-model.md (Search).
--
-- The rows are few and change often, so the index stores the text itself. `kind` says
-- what `ref` points to ('project', 'person' or 'item', by id) and `field` which text it
-- is ('name', 'alias' or 'text'). Removed and merged records stay in the index: the
-- search skips them, or follows the merge, when it reads them.
CREATE VIRTUAL TABLE knowledge_search USING fts5 (
    text,
    kind UNINDEXED,
    ref UNINDEXED,
    field UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- Projects.
CREATE TRIGGER knowledge_search_project_insert AFTER INSERT ON project
BEGIN
    INSERT INTO knowledge_search (text, kind, ref, field) VALUES (NEW.name, 'project', NEW.id, 'name');
END;

CREATE TRIGGER knowledge_search_project_update AFTER UPDATE OF name ON project
BEGIN
    DELETE FROM knowledge_search WHERE kind = 'project' AND ref = OLD.id AND field = 'name';
    INSERT INTO knowledge_search (text, kind, ref, field) VALUES (NEW.name, 'project', NEW.id, 'name');
END;

CREATE TRIGGER knowledge_search_project_delete AFTER DELETE ON project
BEGIN
    DELETE FROM knowledge_search WHERE kind = 'project' AND ref = OLD.id;
END;

CREATE TRIGGER knowledge_search_project_alias_insert AFTER INSERT ON project_alias
BEGIN
    INSERT INTO knowledge_search (text, kind, ref, field) VALUES (NEW.alias, 'project', NEW.project_id, 'alias');
END;

CREATE TRIGGER knowledge_search_project_alias_update AFTER UPDATE ON project_alias
BEGIN
    DELETE FROM knowledge_search
    WHERE kind = 'project' AND ref = OLD.project_id AND field = 'alias' AND text = OLD.alias;
    INSERT INTO knowledge_search (text, kind, ref, field) VALUES (NEW.alias, 'project', NEW.project_id, 'alias');
END;

CREATE TRIGGER knowledge_search_project_alias_delete AFTER DELETE ON project_alias
BEGIN
    DELETE FROM knowledge_search
    WHERE kind = 'project' AND ref = OLD.project_id AND field = 'alias' AND text = OLD.alias;
END;

-- People. The user has no name until they give one: an empty name is not indexed.
CREATE TRIGGER knowledge_search_person_insert AFTER INSERT ON person
WHEN NEW.name <> ''
BEGIN
    INSERT INTO knowledge_search (text, kind, ref, field) VALUES (NEW.name, 'person', NEW.id, 'name');
END;

CREATE TRIGGER knowledge_search_person_update AFTER UPDATE OF name ON person
BEGIN
    DELETE FROM knowledge_search WHERE kind = 'person' AND ref = OLD.id AND field = 'name';
    INSERT INTO knowledge_search (text, kind, ref, field)
    SELECT NEW.name, 'person', NEW.id, 'name' WHERE NEW.name <> '';
END;

CREATE TRIGGER knowledge_search_person_delete AFTER DELETE ON person
BEGIN
    DELETE FROM knowledge_search WHERE kind = 'person' AND ref = OLD.id;
END;

CREATE TRIGGER knowledge_search_person_alias_insert AFTER INSERT ON person_alias
BEGIN
    INSERT INTO knowledge_search (text, kind, ref, field) VALUES (NEW.alias, 'person', NEW.person_id, 'alias');
END;

CREATE TRIGGER knowledge_search_person_alias_update AFTER UPDATE ON person_alias
BEGIN
    DELETE FROM knowledge_search
    WHERE kind = 'person' AND ref = OLD.person_id AND field = 'alias' AND text = OLD.alias;
    INSERT INTO knowledge_search (text, kind, ref, field) VALUES (NEW.alias, 'person', NEW.person_id, 'alias');
END;

CREATE TRIGGER knowledge_search_person_alias_delete AFTER DELETE ON person_alias
BEGIN
    DELETE FROM knowledge_search
    WHERE kind = 'person' AND ref = OLD.person_id AND field = 'alias' AND text = OLD.alias;
END;

-- Items.
CREATE TRIGGER knowledge_search_item_insert AFTER INSERT ON item
BEGIN
    INSERT INTO knowledge_search (text, kind, ref, field) VALUES (NEW.text, 'item', NEW.id, 'text');
END;

CREATE TRIGGER knowledge_search_item_update AFTER UPDATE OF text ON item
BEGIN
    DELETE FROM knowledge_search WHERE kind = 'item' AND ref = OLD.id;
    INSERT INTO knowledge_search (text, kind, ref, field) VALUES (NEW.text, 'item', NEW.id, 'text');
END;

CREATE TRIGGER knowledge_search_item_delete AFTER DELETE ON item
BEGIN
    DELETE FROM knowledge_search WHERE kind = 'item' AND ref = OLD.id;
END;

-- What a library of schema version 6 already holds.
INSERT INTO knowledge_search (text, kind, ref, field)
SELECT name, 'project', id, 'name' FROM project;
INSERT INTO knowledge_search (text, kind, ref, field)
SELECT alias, 'project', project_id, 'alias' FROM project_alias;
INSERT INTO knowledge_search (text, kind, ref, field)
SELECT name, 'person', id, 'name' FROM person WHERE name <> '';
INSERT INTO knowledge_search (text, kind, ref, field)
SELECT alias, 'person', person_id, 'alias' FROM person_alias;
INSERT INTO knowledge_search (text, kind, ref, field)
SELECT text, 'item', id, 'text' FROM item;
