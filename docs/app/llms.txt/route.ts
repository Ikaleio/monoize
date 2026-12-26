import { i18n } from '@/lib/i18n';
import { source } from '@/lib/source';
import { llms } from 'fumadocs-core/source';

export const revalidate = false;

export function GET() {
  return new Response(llms(source).index(i18n.defaultLanguage));
}
