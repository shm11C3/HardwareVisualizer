# 1.10.1 crashes on the virtual Macs of GitHub right after it has made its
# database. Adds the minutes that it would have recorded.
import datetime
import sqlite3
import sys

db = sqlite3.connect(sys.argv[1])
columns = [row[1:3] for row in db.execute("PRAGMA table_info(DATA_ARCHIVE)") if row[1] != "id"]
print(columns)
names = ", ".join(name for name, _ in columns)
marks = ", ".join("?" for _ in columns)
now = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
stamp = db.execute("SELECT timestamp FROM DATA_ARCHIVE LIMIT 1").fetchone()
print("example of a timestamp:", stamp)
for minute in range(5):
    at = (now - datetime.timedelta(minutes=10 - minute)).isoformat()
    db.execute(
        f"INSERT INTO DATA_ARCHIVE ({names}) VALUES ({marks})",
        [at if name == "timestamp" else 20 + minute for name, _ in columns],
    )
db.commit()
