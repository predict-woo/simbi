Convert files/{{ file }} to a markdown mirror at context/{{ file }}.md (create the context/ directory if needed).

If the file is Word, PowerPoint, Excel, OpenDocument, RTF, EPUB, CSV, or PDF, try "{{ anydoc }}" "files/{{ file }}" -o "context/{{ file }}.md" first. Then read the output and verify it against the original; fix or augment it as needed. If the document has embedded images, rerun it with --assets <a temp directory> to extract them, then look at each image and describe it in place in the markdown. If the tool is missing, fails, or does not support the format, find your own way to read the format.

Hard requirement: NO information loss — prefer verbose fidelity over pretty summarization. Tables stay tables, numbers stay exact, all text content is carried over. Describe images/figures in place.

Never modify files/{{ file }} or anything outside context/. Work only with this note's own files: never read, scan, or search anywhere else on disk unless the user explicitly asks. Reply with one line: DONE, or FAILED: <reason>.