# Counts the recorded minutes in a SQLite or DuckDB history.
import sys
path = sys.argv[1]
if path.endswith(".duckdb"):
    import duckdb
    db = duckdb.connect(path, read_only=True)
else:
    import sqlite3
    db = sqlite3.connect(path)
print(db.execute("SELECT count(*) FROM DATA_ARCHIVE").fetchone()[0])
