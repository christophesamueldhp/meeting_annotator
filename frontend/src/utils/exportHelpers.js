export function downloadMarkdownReport(title, transcript, annotations) {
  let md = `# 📝 ${title || 'Catatan Rapat'}\n\n`;
  
  const summary = annotations?.executive_summary || '';
  if (summary) {
    md += `## 📌 Rangkuman Eksekutif\n${summary}\n\n`;
  }

  const actionItems = annotations?.action_items || [];
  if (actionItems.length > 0) {
    md += `## ✅ Action Items & Tugas\n`;
    actionItems.forEach((item) => {
      md += `- [ ] **${item.task}** (PJ: \`${item.assignee || 'TBA'}\` | Deadline: ${item.deadline || '-'})\n`;
    });
    md += `\n`;
  }

  const decisions = annotations?.key_decisions || [];
  if (decisions.length > 0) {
    md += `## 🎯 Keputusan Penting\n`;
    decisions.forEach((d) => {
      md += `- ${d}\n`;
    });
    md += `\n`;
  }

  if (transcript && transcript.length > 0) {
    md += `## 💬 Transkrip Lengkap Percakapan\n`;
    transcript.forEach((seg) => {
      const timeStr = seg.timestamp ? new Date(seg.timestamp * 1000).toLocaleTimeString() : '';
      md += `**${seg.speaker || 'Speaker'}** _(${timeStr})_:\n${seg.transcript}\n\n`;
    });
  }

  triggerDownload(md, `${(title || 'catatan_rapat').toLowerCase().replace(/\s+/g, '_')}.md`, 'text/markdown;charset=utf-8;');
}

export function downloadJsonReport(title, transcript, annotations) {
  const payload = {
    title: title || 'Catatan Rapat',
    exported_at: new Date().toISOString(),
    annotations: annotations || {},
    transcript: transcript || []
  };
  const jsonStr = JSON.stringify(payload, null, 2);
  triggerDownload(jsonStr, `${(title || 'catatan_rapat').toLowerCase().replace(/\s+/g, '_')}.json`, 'application/json;charset=utf-8;');
}

export function downloadDocxReport(title, transcript, annotations) {
  let htmlContent = `
    <html xmlns:o='urn:schemas-microsoft-com:office:office' xmlns:w='urn:schemas-microsoft-com:office:word' xmlns='http://www.w3.org/TR/REC-html40'>
    <head><meta charset='utf-8'><title>${title}</title>
    <style>
      body { font-family: Arial, sans-serif; margin: 30px; line-height: 1.6; color: #1e293b; }
      h1 { color: #0f172a; border-bottom: 2px solid #6366f1; padding-bottom: 8px; }
      h2 { color: #334155; margin-top: 24px; border-bottom: 1px solid #cbd5e1; }
      table { width: 100%; border-collapse: collapse; margin-top: 12px; }
      th, td { border: 1px solid #cbd5e1; padding: 10px; text-align: left; }
      th { background-color: #f1f5f9; color: #0f172a; }
      .speaker { font-weight: bold; color: #4338ca; }
      .timestamp { color: #64748b; font-size: 0.85em; }
    </style>
    </head>
    <body>
      <h1>📝 ${title || 'Catatan Rapat'}</h1>
  `;

  if (annotations?.executive_summary) {
    htmlContent += `<h2>📌 Rangkuman Eksekutif</h2><p>${annotations.executive_summary}</p>`;
  }

  if (annotations?.action_items && annotations.action_items.length > 0) {
    htmlContent += `
      <h2>✅ Action Items & Tugas</h2>
      <table>
        <tr><th>Tugas</th><th>Penanggung Jawab</th><th>Deadline</th><th>Status</th></tr>
        ${annotations.action_items.map(item => `
          <tr>
            <td>${item.task}</td>
            <td>${item.assignee || 'TBA'}</td>
            <td>${item.deadline || '-'}</td>
            <td>${item.status || 'Pending'}</td>
          </tr>
        `).join('')}
      </table>
    `;
  }

  if (annotations?.key_decisions && annotations.key_decisions.length > 0) {
    htmlContent += `<h2>🎯 Keputusan Penting</h2><ul>`;
    annotations.key_decisions.forEach(d => {
      htmlContent += `<li>${d}</li>`;
    });
    htmlContent += `</ul>`;
  }

  if (transcript && transcript.length > 0) {
    htmlContent += `<h2>💬 Transkrip Percakapan</h2>`;
    transcript.forEach(seg => {
      htmlContent += `<p><span class="speaker">${seg.speaker || 'Speaker'}:</span> ${seg.transcript}</p>`;
    });
  }

  htmlContent += `</body></html>`;
  triggerDownload(htmlContent, `${(title || 'catatan_rapat').toLowerCase().replace(/\s+/g, '_')}.doc`, 'application/msword');
}

export function downloadPdfReport(title, transcript, annotations) {
  const printWindow = window.open('', '_blank');
  if (!printWindow) return;

  const htmlContent = `
    <!DOCTYPE html>
    <html>
    <head>
      <title>${title || 'Catatan Rapat'}</title>
      <style>
        body { font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; padding: 40px; color: #0f172a; line-height: 1.6; }
        h1 { font-size: 24px; color: #1e1b4b; border-bottom: 2px solid #6366f1; padding-bottom: 12px; }
        h2 { font-size: 18px; color: #334155; margin-top: 24px; margin-bottom: 12px; }
        p { font-size: 14px; color: #334155; }
        .action-item { background: #f8fafc; border-left: 4px solid #10b981; padding: 10px 14px; margin-bottom: 8px; border-radius: 4px; }
        .decision-item { background: #f0fdf4; border-left: 4px solid #059669; padding: 10px 14px; margin-bottom: 8px; border-radius: 4px; }
        .transcript-item { margin-bottom: 12px; padding-bottom: 8px; border-bottom: 1px solid #f1f5f9; }
        .speaker-tag { font-weight: 600; color: #4f46e5; }
        @media print {
          body { padding: 0; }
        }
      </style>
    </head>
    <body>
      <h1>📝 ${title || 'Catatan Rapat Live Annotator'}</h1>
      ${annotations?.executive_summary ? `<h2>📌 Rangkuman Eksekutif</h2><p>${annotations.executive_summary}</p>` : ''}
      ${annotations?.action_items?.length ? `<h2>✅ Action Items</h2>${annotations.action_items.map(i => `<div class="action-item"><strong>${i.task}</strong> (PJ: ${i.assignee || 'TBA'} | Deadline: ${i.deadline || '-'})</div>`).join('')}` : ''}
      ${annotations?.key_decisions?.length ? `<h2>🎯 Keputusan Penting</h2>${annotations.key_decisions.map(d => `<div class="decision-item">• ${d}</div>`).join('')}` : ''}
      ${transcript?.length ? `<h2>💬 Transkrip Percakapan</h2>${transcript.map(s => `<div class="transcript-item"><span class="speaker-tag">${s.speaker || 'Speaker'}:</span> ${s.transcript}</div>`).join('')}` : ''}
    </body>
    </html>
  `;

  printWindow.document.write(htmlContent);
  printWindow.document.close();
  setTimeout(() => {
    printWindow.focus();
    printWindow.print();
  }, 250);
}

function triggerDownload(content, filename, contentType) {
  const blob = new Blob([content], { type: contentType });
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.setAttribute('download', filename);
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  URL.revokeObjectURL(url);
}
