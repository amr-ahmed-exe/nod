const DOCX_MIME = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';
const TEXT_LIMIT = 200_000;

function limit(value: string) {
  return value
    .replace(/\r\n/g, '\n')
    .replace(/[ \t]+\n/g, '\n')
    .trim()
    .slice(0, TEXT_LIMIT);
}

async function pdfText(data: ArrayBuffer) {
  const [pdf, worker] = await Promise.all([
    import('pdfjs-dist/legacy/build/pdf.mjs'),
    import('pdfjs-dist/legacy/build/pdf.worker.min.mjs?url'),
  ]);
  pdf.GlobalWorkerOptions.workerSrc = worker.default;
  const loading = pdf.getDocument({
    data: new Uint8Array(data),
    verbosity: 0,
    enableXfa: false,
    useWasm: false,
    useWorkerFetch: false,
  });
  const document = await loading.promise;
  try {
    const pages: string[] = [];
    for (let number = 1; number <= document.numPages; number++) {
      const page = await document.getPage(number);
      const content = await page.getTextContent();
      pages.push(
        content.items
          .map((item) => ('str' in item ? item.str : ''))
          .join(' ')
          .trim(),
      );
    }
    return limit(pages.filter(Boolean).join('\n\n'));
  } finally {
    await loading.destroy();
  }
}

async function docxText(data: ArrayBuffer) {
  const mammoth = await import('mammoth');
  const { value } = await mammoth.convertToHtml({ arrayBuffer: data });
  const html = value
    .replace(/<\/(p|h[1-6]|li|tr|div)>/gi, '\n')
    .replace(/<br\s*\/?>/gi, '\n')
    .replace(/<[^>]+>/g, ' ');
  const area = document.createElement('textarea');
  area.innerHTML = html;
  return limit(area.value);
}

export async function extractCvText(file: File) {
  const name = file.name.toLowerCase();
  if (file.type === 'application/pdf' || name.endsWith('.pdf'))
    return pdfText(await file.arrayBuffer());
  if (file.type === DOCX_MIME || name.endsWith('.docx')) return docxText(await file.arrayBuffer());
  throw new Error('A CV must be a PDF or a Word (.docx) file.');
}
