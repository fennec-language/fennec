import type { APIRoute } from 'astro';

// Every page's address, for search engines: each page in this folder but this one and the 404.
const pages = import.meta.glob('./**/*.{astro,md}');

export const GET: APIRoute = ({ site }) => {
  const paths = Object.keys(pages)
    .map((file) => file.replace(/^\.\//, '').replace(/\.(astro|md)$/, ''))
    .filter((path) => path !== '404')
    .map((path) => (path === 'index' ? '' : `${path.replace(/\/index$/, '')}/`))
    .sort();
  const urls = paths.map((path) => `  <url><loc>${new URL(path, site)}</loc></url>`).join('\n');
  const xml = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${urls}
</urlset>
`;
  return new Response(xml, { headers: { 'Content-Type': 'application/xml' } });
};
