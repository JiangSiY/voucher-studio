#!/usr/bin/env python3
"""One-time v4 -> v5 migration for vouchers and attachments.

Reads v4 read-only, snapshots it, and writes v5 documents/attachments in one
transaction. Refuses to run while the v5 service holds the instance lock.

Usage:
  python3 scripts/import-v4.py                  # plan only
  python3 scripts/import-v4.py --apply          # apply to v5 data dir
  python3 scripts/import-v4.py --apply --v5-data /tmp/v5-copy
"""

from __future__ import annotations

import argparse
import calendar
import fcntl
import hashlib
import json
import os
import shutil
import sqlite3
import sys
import tempfile
from datetime import datetime
from pathlib import Path

DEFAULT_V4 = Path.home() / "Library/Application Support/VoucherStudio"
DEFAULT_V5 = Path.home() / "Library/Application Support/VoucherStudioV5"
NOW = datetime.now().strftime("%Y-%m-%d %H:%M:%S")


def log(message: str) -> None:
    print(message, flush=True)


def norm_time(value: str | None) -> str:
    if not value:
        return NOW
    text = value.strip().replace("Z", "+00:00")
    try:
        dt = datetime.fromisoformat(text)
        return dt.astimezone().strftime("%Y-%m-%d %H:%M:%S")
    except ValueError:
        return text[:19].replace("T", " ") or NOW


def parse_tags(raw: str) -> list[str]:
    try:
        value = json.loads(raw or "[]")
        return [str(item) for item in value] if isinstance(value, list) else []
    except json.JSONDecodeError:
        return []


def direction_for(tags: list[str]) -> str:
    if "支出" in tags or "-" in tags:
        return "payable"
    if "收入" in tags or "+" in tags:
        return "receivable"
    return "none"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def safe_name(name: str) -> str:
    value = os.path.basename(name or "attachment")
    value = value.replace("/", "_").replace("\\", "_").strip()
    return value or "attachment"


def snapshot(src_db: Path, dst_db: Path) -> None:
    """Copy a consistent DB even when a stopped WAL database has no -shm file."""
    wal = Path(str(src_db) + "-wal")
    uri = f"file:{src_db}?mode=ro" if wal.exists() else f"file:{src_db}?mode=ro&immutable=1"
    try:
        src = sqlite3.connect(uri, uri=True)
        dst = sqlite3.connect(dst_db)
        try:
            src.backup(dst)
        finally:
            dst.close()
            src.close()
        return
    except sqlite3.OperationalError:
        pass

    # Fallback for a cleanly stopped WAL DB without -shm: copy, then back up the copy.
    source_copy = Path(str(dst_db) + ".source")
    shutil.copy2(src_db, source_copy)
    for suffix in ("-wal", "-shm"):
        side = Path(str(src_db) + suffix)
        if side.exists():
            shutil.copy2(side, Path(str(source_copy) + suffix))
    src = sqlite3.connect(source_copy)
    dst = sqlite3.connect(dst_db)
    try:
        src.backup(dst)
    finally:
        dst.close()
        src.close()
        for suffix in ("", "-wal", "-shm"):
            Path(str(source_copy) + suffix).unlink(missing_ok=True)


def load_v4(data_dir: Path, work: Path) -> sqlite3.Connection:
    src_db = data_dir / "voucher.db"
    if not src_db.is_file():
        raise SystemExit(f"v4 database not found: {src_db}")
    snap = work / "v4-snapshot.db"
    snapshot(src_db, snap)
    conn = sqlite3.connect(f"file:{snap}?mode=ro", uri=True)
    conn.row_factory = sqlite3.Row
    return conn


def acquire_lock(data_dir: Path):
    data_dir.mkdir(parents=True, exist_ok=True)
    handle = (data_dir / ".instance.lock").open("a+")
    try:
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        handle.close()
        raise SystemExit(
            f"v5 service appears to be running (lock held): {data_dir}. Stop it first."
        )
    return handle


def plan(v4: sqlite3.Connection) -> dict:
    counts = {
        "vouchers": v4.execute("SELECT COUNT(*) FROM vouchers").fetchone()[0],
        "attachments": v4.execute("SELECT COUNT(*) FROM attachments").fetchone()[0],
        "parties": v4.execute("SELECT COUNT(*) FROM parties").fetchone()[0],
        "projects": v4.execute("SELECT COUNT(*) FROM projects").fetchone()[0],
    }
    total = v4.execute("SELECT COALESCE(SUM(amount_cents),0) FROM vouchers").fetchone()[0]
    dates = v4.execute("SELECT MIN(voucher_date), MAX(voucher_date) FROM vouchers").fetchone()
    statuses = dict(v4.execute("SELECT status, COUNT(*) FROM vouchers GROUP BY status"))
    return {
        "counts": counts,
        "amount_cents": total,
        "date_range": list(dates),
        "v4_statuses": statuses,
    }


def prepare_docs(v4: sqlite3.Connection, v5_parties: dict[str, str], batch: str) -> list[dict]:
    attachment_docs = {
        row[0]
        for row in v4.execute("SELECT DISTINCT voucher_id FROM attachments")
    }
    docs = []
    for row in v4.execute(
        "SELECT id, voucher_no, voucher_date, description, counterparty, amount_cents,"
        " status, tags, note, created_at, updated_at FROM vouchers ORDER BY id"
    ):
        tags = parse_tags(row["tags"])
        note_parts = [
            f"v4单号: {row['voucher_no']}",
            f"v4对方: {row['counterparty']}" if row["counterparty"] else "",
            f"v4标签: {','.join(tags)}" if tags else "",
            row["note"] or "",
        ]
        note = "\n".join(part for part in note_parts if part)
        has_attachment = row["id"] in attachment_docs
        docs.append(
            {
                "v4_id": row["id"],
                "doc_no": row["voucher_no"],
                "doc_date": row["voucher_date"],
                "period": row["voucher_date"][:7],
                "doc_kind": "other",
                "direction": direction_for(tags),
                "biz_type": "其他",
                "party_no": v5_parties.get(row["counterparty"] or ""),
                "amount_cents": int(row["amount_cents"] or 0),
                "summary": row["description"] or row["counterparty"] or row["voucher_no"],
                "status": "archived" if has_attachment else "reviewed",
                "page_count": 1 if has_attachment else 0,
                "note": note,
                "tags": tags,
                "created_at": norm_time(row["created_at"]),
                "updated_at": norm_time(row["updated_at"]),
                "import_batch_no": batch,
            }
        )
    return docs


def apply(v4: sqlite3.Connection, v4_data: Path, v5_data: Path) -> dict:
    v5_db = v5_data / "voucher.db"
    if not v5_db.is_file():
        raise SystemExit(f"v5 database not found: {v5_db}")
    conn = sqlite3.connect(v5_db, isolation_level=None)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA foreign_keys = ON")
    conn.execute("PRAGMA busy_timeout = 5000")

    existing = conn.execute("SELECT COUNT(*) FROM documents").fetchone()[0]
    if existing:
        raise SystemExit(f"refusing to import into non-empty v5 documents ({existing} rows)")

    parties = {
        row["name"]: row["party_no"]
        for row in conn.execute("SELECT party_no, name FROM parties")
    }
    docs = prepare_docs(v4, parties, "IMP-V4-PENDING")

    periods = sorted({doc["period"] for doc in docs} | {datetime.now().strftime("%Y-%m")})
    closed = [
        row[0]
        for row in conn.execute(
            "SELECT period FROM gl_periods WHERE status = 'closed' AND period IN (%s)"
            % ",".join("?" * len(periods)),
            periods,
        )
    ]
    if closed:
        raise SystemExit(f"refusing to import into closed periods: {', '.join(closed)}")

    stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
    batch = f"IMP-V4-{stamp}"
    for doc in docs:
        doc["import_batch_no"] = batch

    pre_dir = v5_data / "backups" / f"pre-import-{stamp}"
    pre_dir.mkdir(parents=True, exist_ok=True)
    snapshot(v5_db, pre_dir / "voucher.db")
    manifest = {
        "createdAt": NOW,
        "kind": "pre-import",
        "v4Vouchers": len(docs),
        "v4Attachments": len(list(v4.execute("SELECT id FROM attachments"))),
    }
    (pre_dir / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2))

    copied: list[Path] = []
    attachments = list(
        v4.execute(
            "SELECT id, voucher_id, file_name, file_path, file_hash, file_size, mime_type,"
            " ocr_status, ocr_text, created_at FROM attachments ORDER BY id"
        )
    )
    by_voucher = {doc["v4_id"]: doc for doc in docs}
    ocr_text_by_hash = {
        row[0]: row[1] for row in v4.execute("SELECT cache_key, text FROM ocr_cache")
    }
    ocr_fields_by_hash = {
        row[0]: {"engine": row[1], "model": row[2], "fields": row[3]}
        for row in v4.execute(
            "SELECT cache_key, engine, model, fields_json FROM ocr_field_cache"
        )
    }
    v4_attach_root = (v4_data / "attachments").resolve()
    attachment_plan = []
    seq_by_doc: dict[str, int] = {}
    for row in attachments:
        doc = by_voucher.get(row["voucher_id"])
        if not doc:
            continue
        source = (v4_attach_root / row["file_path"]).resolve()
        if v4_attach_root not in source.parents or not source.is_file():
            raise SystemExit(f"missing or unsafe attachment: {source}")
        seq = seq_by_doc.get(doc["doc_no"], 0) + 1
        seq_by_doc[doc["doc_no"]] = seq
        target_name = safe_name(row["file_name"])
        attachment_no = f"ATT-{doc['doc_no']}-{seq}"
        attachment_plan.append(
            {
                "row": row,
                "doc": doc,
                "source": source,
                "target_name": target_name,
                "attachment_no": attachment_no,
            }
        )

    try:
        conn.execute("BEGIN IMMEDIATE")
        for period in periods:
            year, month = map(int, period.split("-"))
            last_day = calendar.monthrange(year, month)[1]
            conn.execute(
                "INSERT OR IGNORE INTO gl_periods(period,start_date,end_date,status,created_at)"
                " VALUES (?,?,?,'open',?)",
                (period, f"{period}-01", f"{period}-{last_day:02d}", NOW),
            )

        total_rows = len(docs) + len(attachment_plan)
        conn.execute(
            "INSERT INTO import_batches(batch_no,kind,file_name,status,total_rows,ok_rows,error_rows,created_at,finished_at)"
            " VALUES (?,?,?,?,?,?,?,?,?)",
            (batch, "documents", "v4-migration", "completed", total_rows, total_rows, 0, NOW, NOW),
        )

        for index, doc in enumerate(docs, 1):
            conn.execute(
                """INSERT INTO documents(
                    doc_no,doc_date,period,doc_kind,direction,biz_type,dest,
                    party_no,project_no,amount_cents,adj_cents,adj_reason,
                    summary,material_name,quantity,unit,ticket_type,invoice_no,invoice_date,
                    status,reversal_of,archive_name,named_at,page_count,source,import_batch_no,
                    note,created_at,updated_at)
                   VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                (
                    doc["doc_no"], doc["doc_date"], doc["period"], doc["doc_kind"],
                    doc["direction"], doc["biz_type"], None, doc["party_no"], None,
                    doc["amount_cents"], 0, "", doc["summary"], "", None, "", "", "", None,
                    doc["status"], None, "", None, doc["page_count"], "import",
                    doc["import_batch_no"], doc["note"], doc["created_at"], doc["updated_at"],
                ),
            )
            conn.execute(
                "INSERT INTO external_refs(system,entity_type,entity_no,external_id,is_current,created_at)"
                " VALUES ('v4','document',?,?,1,?)",
                (doc["doc_no"], str(doc["v4_id"]), NOW),
            )
            conn.execute(
                "INSERT INTO import_rows(batch_no,row_no,status,message,raw_json)"
                " VALUES (?,?,?,?,?)",
                (batch, index, "ok", f"v4:{doc['doc_no']}", json.dumps(doc, ensure_ascii=False)),
            )

        for index, item in enumerate(attachment_plan, len(docs) + 1):
            row = item["row"]
            doc = item["doc"]
            target_dir = v5_data / "attachments" / doc["doc_no"]
            target_dir.mkdir(parents=True, exist_ok=True)
            target = target_dir / f"{item['attachment_no']}-{item['target_name']}"
            shutil.copy2(item["source"], target)
            copied.append(target)
            digest = sha256_file(target)
            cache_key = row["file_hash"]
            ocr_text = ocr_text_by_hash.get(cache_key) or row["ocr_text"] or ""
            ocr_meta = ocr_fields_by_hash.get(cache_key)
            ocr_fields = {}
            if ocr_meta:
                try:
                    raw = json.loads(ocr_meta["fields"])
                    if isinstance(raw, dict):
                        if raw.get("amount"):
                            ocr_fields["amount"] = raw["amount"]
                            ocr_fields["signedAmount"] = raw["amount"]
                        party = raw.get("counterparty") or raw.get("merchant")
                        if party:
                            ocr_fields["partyName"] = party
                        if raw.get("date"):
                            ocr_fields["invoiceDate"] = raw["date"]
                        ocr_fields["v4"] = raw
                except json.JSONDecodeError:
                    pass
            conn.execute(
                """INSERT INTO attachments(
                    attachment_no,document_no,file_name,mime_type,size_bytes,sha256,
                    storage_path,page_no,is_primary,ocr_status,ocr_confidence,ocr_text,
                    ocr_fields_json,ocr_started_at,ocr_finished_at,ocr_duration_ms,
                    ocr_model,ocr_engine,ocr_error,created_at)
                   VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                (
                    item["attachment_no"], doc["doc_no"], item["target_name"],
                    row["mime_type"] or "application/octet-stream", target.stat().st_size,
                    digest, str(target.relative_to(v5_data)), 1, 1,
                    "done" if ocr_text.strip() else "pending", None, ocr_text,
                    json.dumps(ocr_fields, ensure_ascii=False),
                    None, None, None,
                    (ocr_meta or {}).get("model", ""), (ocr_meta or {}).get("engine", "v4"),
                    "", norm_time(row["created_at"]),
                ),
            )
            conn.execute(
                "INSERT INTO import_rows(batch_no,row_no,status,message,raw_json)"
                " VALUES (?,?,?,?,?)",
                (batch, index, "ok", f"v4-attachment:{row['id']}",
                 json.dumps({"attachment": item["attachment_no"]}, ensure_ascii=False)),
            )

        conn.execute(
            "INSERT INTO audit_events(entity_type,entity_no,action,actor,payload_json,created_at)"
            " VALUES ('import',?,'v4_migration','owner',?,?)",
            (batch, json.dumps({"documents": len(docs), "attachments": len(attachment_plan)}), NOW),
        )
        conn.execute("COMMIT")
    except Exception:
        conn.execute("ROLLBACK")
        for path in copied:
            path.unlink(missing_ok=True)
        raise

    fk_bad = conn.execute("PRAGMA foreign_key_check").fetchall()
    integrity = conn.execute("PRAGMA integrity_check").fetchone()[0]
    conn.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    check = {
        "documents": conn.execute("SELECT COUNT(*) FROM documents").fetchone()[0],
        "attachments": conn.execute("SELECT COUNT(*) FROM attachments").fetchone()[0],
        "amount_cents": conn.execute("SELECT COALESCE(SUM(amount_cents),0) FROM documents").fetchone()[0],
        "archived": conn.execute("SELECT COUNT(*) FROM documents WHERE status='archived'").fetchone()[0],
        "reviewed": conn.execute("SELECT COUNT(*) FROM documents WHERE status='reviewed'").fetchone()[0],
        "ocr_chars": conn.execute("SELECT COALESCE(SUM(LENGTH(ocr_text)),0) FROM attachments").fetchone()[0],
        "periods": conn.execute("SELECT COUNT(*) FROM gl_periods").fetchone()[0],
        "integrity": integrity,
        "foreign_key_errors": len(fk_bad),
    }
    expected = {
        "documents": len(docs),
        "attachments": len(attachment_plan),
        "amount_cents": sum(doc["amount_cents"] for doc in docs),
        "archived": sum(1 for doc in docs if doc["status"] == "archived"),
        "reviewed": sum(1 for doc in docs if doc["status"] == "reviewed"),
    }
    summary = {
        "batch": batch,
        "preImport": str(pre_dir),
        "expected": expected,
        "actual": check,
        "ok": all(check[key] == value for key, value in expected.items())
        and check["integrity"] == "ok"
        and check["foreign_key_errors"] == 0,
    }
    (v5_data / "import-v4-summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2))
    return summary


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--v4-data", type=Path, default=DEFAULT_V4)
    parser.add_argument("--v5-data", type=Path, default=DEFAULT_V5)
    parser.add_argument("--apply", action="store_true")
    args = parser.parse_args()

    work = Path(tempfile.mkdtemp(prefix="v5-import-v4-"))
    lock = None
    try:
        v4 = load_v4(args.v4_data, work)
        info = plan(v4)
        log(f"v4: {json.dumps(info, ensure_ascii=False)}")
        if not args.apply:
            target = sqlite3.connect(f"file:{args.v5_data / 'voucher.db'}?mode=ro", uri=True)
            existing = target.execute("SELECT COUNT(*) FROM documents").fetchone()[0]
            target.close()
            log(f"v5 existing documents: {existing}")
            log("plan only; pass --apply to write")
            return 0

        lock = acquire_lock(args.v5_data)
        # Build the plan twice: once with a placeholder batch, then the real batch is used.
        summary = apply(v4, args.v4_data, args.v5_data)
        log(json.dumps(summary, ensure_ascii=False, indent=2))
        return 0 if summary["ok"] else 1
    finally:
        if lock:
            lock.close()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
