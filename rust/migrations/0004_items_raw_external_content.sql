-- items_raw keeps only its index and reads title and body from items (external content), so the
-- store no longer holds a second copy of every title and body. An external-content index is told
-- what to remove: the triggers pass the old values with the 'delete' command.
DROP TRIGGER IF EXISTS items_ai;
DROP TRIGGER IF EXISTS items_ad;
DROP TRIGGER IF EXISTS items_au;
DROP TABLE IF EXISTS items_raw;

CREATE VIRTUAL TABLE items_raw USING fts5(
  title,
  body,
  content='items',
  content_rowid='rowid',
  tokenize='unicode61 remove_diacritics 0'
);

CREATE TRIGGER items_ai AFTER INSERT ON items BEGIN
  INSERT INTO items_fold(rowid, refs, title, tags, body)
  VALUES (new.rowid, sm_fold(new.refs), sm_fold(new.title), sm_fold(new.tags), sm_fold(new.body));
  INSERT INTO items_raw(rowid, title, body)
  VALUES (new.rowid, new.title, new.body);
END;

CREATE TRIGGER items_ad AFTER DELETE ON items BEGIN
  DELETE FROM items_fold WHERE rowid = old.rowid;
  INSERT INTO items_raw(items_raw, rowid, title, body)
  VALUES ('delete', old.rowid, old.title, old.body);
END;

CREATE TRIGGER items_au AFTER UPDATE ON items BEGIN
  DELETE FROM items_fold WHERE rowid = old.rowid;
  INSERT INTO items_raw(items_raw, rowid, title, body)
  VALUES ('delete', old.rowid, old.title, old.body);
  INSERT INTO items_fold(rowid, refs, title, tags, body)
  VALUES (new.rowid, sm_fold(new.refs), sm_fold(new.title), sm_fold(new.tags), sm_fold(new.body));
  INSERT INTO items_raw(rowid, title, body)
  VALUES (new.rowid, new.title, new.body);
END;

INSERT INTO items_raw(items_raw) VALUES('rebuild');
