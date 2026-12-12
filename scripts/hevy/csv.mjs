// RFC 4180 reader for the Hevy export: one row per set, but a cell may be
// quoted and then hold commas, doubled quotes and newlines (exercise notes
// routinely do). Header names are the contract the rest of the importer reads,
// so they are trimmed here, once.

const BOM = 0xfeff;

/** Raw grid of cells. `\r\n`, `\n` and a lone `\r` all end a record. */
export function parseCsv(text) {
  const source = text.charCodeAt(0) === BOM ? text.slice(1) : text;
  const rows = [];
  let row = [];
  let field = "";
  let inQuotes = false;
  let index = 0;

  const endField = () => {
    row.push(field);
    field = "";
  };
  const endRow = () => {
    endField();
    rows.push(row);
    row = [];
  };

  while (index < source.length) {
    const char = source[index];
    if (inQuotes) {
      if (char === '"') {
        if (source[index + 1] === '"') {
          field += '"';
          index += 2;
          continue;
        }
        inQuotes = false;
        index += 1;
        continue;
      }
      field += char;
      index += 1;
      continue;
    }
    if (char === '"') {
      inQuotes = true;
      index += 1;
      continue;
    }
    if (char === ",") {
      endField();
      index += 1;
      continue;
    }
    if (char === "\r" || char === "\n") {
      if (char === "\r" && source[index + 1] === "\n") index += 1;
      endRow();
      index += 1;
      continue;
    }
    field += char;
    index += 1;
  }
  if (inQuotes) throw new Error("CSV ends inside a quoted cell");
  if (field !== "" || row.length > 0) endRow();
  // A trailing newline leaves one empty record; blank lines are not records.
  return rows.filter((cells) => !(cells.length === 1 && cells[0].trim() === ""));
}

/**
 * Header-mapped records. `line` is the 1-based record number (the header is
 * record 1), which is what an error message needs to be actionable.
 */
export function readCsvRecords(text) {
  const rows = parseCsv(text);
  if (rows.length === 0) throw new Error("CSV holds no header row");
  const headers = rows[0].map((header) => header.trim());
  const seen = new Set();
  for (const header of headers) {
    if (header === "") throw new Error("CSV header row holds an empty column name");
    if (seen.has(header)) throw new Error(`CSV header row repeats column "${header}"`);
    seen.add(header);
  }
  const records = [];
  for (let index = 1; index < rows.length; index += 1) {
    const cells = rows[index];
    if (cells.length > headers.length) {
      throw new Error(
        `CSV line ${index + 1} has ${cells.length} cells for ${headers.length} columns`,
      );
    }
    const fields = {};
    for (let column = 0; column < headers.length; column += 1) {
      fields[headers[column]] = cells[column] ?? "";
    }
    records.push({ line: index + 1, fields });
  }
  return { headers, records };
}
