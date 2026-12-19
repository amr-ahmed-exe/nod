import { expect, it } from 'vitest';
import { fileMimeType } from '../../shared/files';
import {
  applyCsvEdits,
  applyWorkbookEdits,
  cellKey,
  formatExcelDate,
  hasUnsupportedXlsxParts,
  xlsxHasStyles,
  isEditableSheet,
  isRightToLeftSheet,
  isValidUtf8,
} from './sheet-edit';

it('spreadsheet edits preserve full CSV and XLSX workbooks, quoting, types and markdown MIME', async () => {
  expect(fileMimeType('notes.markdown')).toBe('text/markdown');
  const csvSource =
    '\uFEFFitem;qty;note\n' +
    Array.from({ length: 210 }, (_, index) => `row-${index};${index};ok`).join('\n');
  const csvBytes = applyCsvEdits(
    csvSource,
    'budget.csv',
    'text/csv',
    new Map([
      [cellKey(0, 1, 2), 'updated; "quoted"'],
      [cellKey(0, 211, 0), 'appended'],
      [cellKey(0, 0, 3), 'extra'],
    ]),
    1,
    1,
  );
  const csvOut = new TextDecoder('utf-8', { ignoreBOM: true }).decode(csvBytes);
  expect(csvOut.startsWith('\uFEFF')).toBe(true);
  const lines = csvOut.slice(1).split('\n');
  expect(lines.length).toBe(212);
  expect(lines[0]).toBe('item;qty;note;extra');
  expect(lines[1]).toBe('row-0;0;"updated; ""quoted""";');
  expect(lines[205]).toBe('row-204;204;ok;');
  expect(lines[211]).toBe('appended;;;');

  const { read, utils, write } = await import('@e965/xlsx');
  const workbook = utils.book_new();
  const budgetSheet = utils.aoa_to_sheet([
    ['Name', 'Amount', 'Rate', 'Date', 'When', 'Time'],
    ['Alpha', 10, 0.12, 46023, 46023.604166666664, 0.6041666666666666],
    ['Beta', 20, 0.25, 46024, 46024.375, 0.375],
  ]);
  budgetSheet.C2.z = '0%';
  budgetSheet.D2.z = 'm/d/yy';
  budgetSheet.E2.z = 'm/d/yy h:mm';
  budgetSheet.F2.z = 'h:mm AM/PM';
  expect(formatExcelDate(46023, 'm/d/yy')).toBe('2026-01-01');
  expect(formatExcelDate(46023.604166666664, 'm/d/yy h:mm')).toBe('2026-01-01 14:30');
  expect(formatExcelDate(0.6041666666666666, 'h:mm AM/PM')).toBe('14:30');
  utils.book_append_sheet(workbook, budgetSheet, 'Budget');
  utils.book_append_sheet(workbook, utils.aoa_to_sheet([['Keep', 99]]), 'Notes');
  const original = write(workbook, { type: 'array', bookType: 'xlsx' }) as ArrayBuffer;
  expect(await hasUnsupportedXlsxParts(original)).toBe(false);
  const edited = await applyWorkbookEdits(
    original,
    new Map([
      [cellKey(0, 1, 1), '42.5'],
      [cellKey(0, 2, 0), 'Gamma'],
      [cellKey(0, 1, 2), '15%'],
      [cellKey(0, 1, 3), '2026-03-15'],
      [cellKey(0, 1, 4), '2026-03-15 16:45'],
      [cellKey(0, 1, 5), '4:45 PM'],
      [cellKey(0, 3, 1), '=== done'],
    ]),
    new Map([[0, 1]]),
  );
  const reopened = read(edited, { type: 'array', cellFormula: true, cellNF: true });
  expect(reopened.SheetNames).toEqual(['Budget', 'Notes']);
  expect(reopened.Sheets.Budget.B2.t).toBe('n');
  expect(reopened.Sheets.Budget.B2.v).toBe(42.5);
  expect(reopened.Sheets.Budget.A3.v).toBe('Gamma');
  expect(reopened.Sheets.Budget.C2.t).toBe('n');
  expect(reopened.Sheets.Budget.C2.v).toBe(0.15);
  expect(reopened.Sheets.Budget.C2.z).toBe('0%');
  expect(reopened.Sheets.Budget.D2.t).toBe('n');
  expect(reopened.Sheets.Budget.D2.z).toBe('m/d/yy');
  expect(formatExcelDate(reopened.Sheets.Budget.D2.v, 'm/d/yy')).toBe('2026-03-15');
  expect(reopened.Sheets.Budget.E2.t).toBe('n');
  expect(reopened.Sheets.Budget.E2.z).toBe('m/d/yy h:mm');
  expect(formatExcelDate(reopened.Sheets.Budget.E2.v, 'm/d/yy h:mm')).toBe('2026-03-15 16:45');
  expect(reopened.Sheets.Budget.F2.t).toBe('n');
  expect(reopened.Sheets.Budget.F2.z).toBe('h:mm AM/PM');
  expect(formatExcelDate(reopened.Sheets.Budget.F2.v, 'h:mm AM/PM')).toBe('16:45');
  expect(reopened.Sheets.Budget.B4.t).toBe('s');
  expect(reopened.Sheets.Budget.B4.v).toBe('=== done');
  expect(reopened.Sheets.Budget.B4.f).toBe(undefined);
  expect(reopened.Sheets.Notes.A1.v).toBe('Keep');
  expect(reopened.Sheets.Notes.B1.v).toBe(99);

  const { zipSync } = await import('fflate');
  const chartZip = zipSync({
    'xl/worksheets/sheet1.xml': new TextEncoder().encode('<worksheet/>'),
    'xl/charts/chart1.xml': new TextEncoder().encode('<chartSpace/>'),
  });
  expect(await hasUnsupportedXlsxParts(chartZip.buffer as ArrayBuffer)).toBe(true);
  const cfZip = zipSync({
    'xl/worksheets/sheet1.xml': new TextEncoder().encode(
      '<worksheet><conditionalFormatting sqref="A1"/></worksheet>',
    ),
  });
  expect(await hasUnsupportedXlsxParts(cfZip.buffer as ArrayBuffer)).toBe(true);

  const offsetWb = utils.book_new();
  utils.book_append_sheet(
    offsetWb,
    { B2: { t: 's', v: 'Name' }, C2: { t: 'n', v: 10 }, '!ref': 'B2:C2' },
    'Offset',
  );
  const offsetBuf = write(offsetWb, { type: 'array', bookType: 'xlsx' }) as ArrayBuffer;
  const offsetEdited = await applyWorkbookEdits(
    offsetBuf,
    new Map([[cellKey(0, 0, 0), 'TopLeft']]),
  );
  const offsetReopened = read(offsetEdited, { type: 'array' });
  expect(offsetReopened.Sheets.Offset['!ref']).toBe('A1:C2');
  expect(offsetReopened.Sheets.Offset.A1.v).toBe('TopLeft');
  expect(offsetReopened.Sheets.Offset.B2.v).toBe('Name');

  const crlfEdited = applyCsvEdits(
    'a,b\r\n1,2\r\n',
    'win.csv',
    'text/csv',
    new Map([[cellKey(0, 1, 0), '9']]),
  );
  expect(new TextDecoder().decode(crlfEdited)).toBe('a,b\r\n9,2\r\n');

  const hugeCsv = 'a,b\n' + '1,2\n'.repeat(150_000);
  const hugeEdited = applyCsvEdits(
    hugeCsv,
    'huge.csv',
    'text/csv',
    new Map([[cellKey(0, 1, 0), '99']]),
  );
  expect(new TextDecoder().decode(hugeEdited).startsWith('a,b\n99,2\n')).toBe(true);

  expect(isValidUtf8(new TextEncoder().encode('café').buffer as ArrayBuffer)).toBe(true);
  expect(isValidUtf8(new Uint8Array([0x63, 0x61, 0x66, 0xe9]).buffer)).toBe(false);

  const bomRestored = applyCsvEdits(
    'a,b\n1,2',
    'bom.csv',
    'text/csv',
    new Map([[cellKey(0, 1, 0), '9']]),
    0,
    0,
    true,
  );
  expect([...bomRestored.slice(0, 3)]).toEqual([0xef, 0xbb, 0xbf]);

  const trailingEmptyQuoted = applyCsvEdits(
    'a\n""',
    'single.csv',
    'text/csv',
    new Map([[cellKey(0, 0, 0), 'header']]),
  );
  expect(new TextDecoder().decode(trailingEmptyQuoted)).toBe('header\n');

  const nativeDateWb = utils.book_new();
  utils.book_append_sheet(
    nativeDateWb,
    {
      A1: { t: 's', v: 'Date' },
      A2: { t: 'd', v: new Date(Date.UTC(2026, 0, 1)), z: 'General' },
      '!ref': 'A1:A2',
    },
    'Dates',
  );
  const nativeDateBuf = write(nativeDateWb, {
    type: 'array',
    bookType: 'xlsx',
    cellDates: true,
  }) as ArrayBuffer;
  const nativeDateEdited = await applyWorkbookEdits(
    nativeDateBuf,
    new Map([[cellKey(0, 1, 0), '2026-04-20']]),
  );
  const nativeDateReopened = read(nativeDateEdited, { type: 'array', cellNF: true });
  expect(nativeDateReopened.Sheets.Dates.A2.t).toBe('n');
  expect(nativeDateReopened.Sheets.Dates.A2.z).toBe('yyyy-mm-dd');
  expect(
    formatExcelDate(nativeDateReopened.Sheets.Dates.A2.v, nativeDateReopened.Sheets.Dates.A2.z),
  ).toBe('2026-04-20');
});

it('only CSV, TSV and Excel workbooks are editable and a workbook that links out opens read-only', async () => {
  expect(isEditableSheet('csv', 'a.csv', 'text/csv')).toBe(true);
  expect(isEditableSheet('spreadsheet', 'a.xlsx', '')).toBe(true);
  expect(isEditableSheet('spreadsheet', 'a.xls', 'application/vnd.ms-excel')).toBe(false);
  expect(isEditableSheet('text', 'a.md', 'text/markdown')).toBe(false);
  const { zipSync } = await import('fflate');
  const linked = zipSync({
    'xl/worksheets/sheet1.xml': new TextEncoder().encode('<worksheet/>'),
    'xl/externalLinks/externalLink1.xml': new TextEncoder().encode('<externalLink/>'),
  });
  expect(await hasUnsupportedXlsxParts(linked.buffer as ArrayBuffer)).toBe(true);
  expect(await hasUnsupportedXlsxParts(new Uint8Array([1, 2, 3]).buffer)).toBe(true);
});

it('a sheet reads right to left only when most of its text starts with a right-to-left letter', () => {
  const arabic = [
    ['الصنف', 'الكمية', 'السعر'],
    ['منتج 1', '2', '4.00'],
    ['منتج 2', '3', '6.50'],
  ];
  expect(isRightToLeftSheet(arabic)).toBe(true);
  expect(
    isRightToLeftSheet([
      ['שם', 'כמות'],
      ['תפוח', '5'],
    ]),
  ).toBe(true);
  expect(
    isRightToLeftSheet([
      ['Item', 'Qty'],
      ['Widget', '2'],
    ]),
  ).toBe(false);
  expect(
    isRightToLeftSheet([
      ['Item', 'الصنف'],
      ['Widget', '2'],
      ['Gadget', '3'],
    ]),
  ).toBe(false);
  expect(
    isRightToLeftSheet([
      ['1', '2.5'],
      ['', ''],
    ]),
  ).toBe(false);
  expect(isRightToLeftSheet([])).toBe(false);
});

it('a typed cell that starts with = is saved as a formula and a styled workbook is detected', async () => {
  const { read, utils, write } = await import('@e965/xlsx');
  const workbook = utils.book_new();
  utils.book_append_sheet(workbook, utils.aoa_to_sheet([[1], [2]]), 'Sheet1');
  const plain = write(workbook, { type: 'array', bookType: 'xlsx' }) as ArrayBuffer;
  expect(await xlsxHasStyles(plain)).toBe(false);
  const edited = await applyWorkbookEdits(
    plain,
    new Map([
      [cellKey(0, 2, 0), '=A1+A2'],
      [cellKey(0, 3, 0), '=== plain text'],
    ]),
  );
  const reopened = read(edited, { type: 'array', cellFormula: true });
  expect(reopened.Sheets.Sheet1.A3.f).toBe('A1+A2');
  expect(reopened.Sheets.Sheet1.A4.t).toBe('s');
  const { zipSync, strToU8 } = await import('fflate');
  const styled = zipSync({
    'xl/styles.xml': strToU8('<styleSheet><fonts count="2"/><cellXfs count="3"/></styleSheet>'),
  });
  expect(await xlsxHasStyles(styled.buffer as ArrayBuffer)).toBe(true);
});
