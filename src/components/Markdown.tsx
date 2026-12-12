import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useTranslation } from "react-i18next";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

interface Props {
  text: string;
  /** Dépôt GitHub d'où vient le texte : sert à résoudre les liens relatifs. */
  owner: string;
  repo: string;
}

/** Lien absolu https ou lien relatif résolu sur GitHub ; `null` pour tout le reste (javascript:, data:…). */
export function resolveHref(href: string | undefined, owner: string, repo: string): string | null {
  if (href === undefined || href === "") return null;
  if (href.startsWith("#")) return null;
  if (/^https:\/\//i.test(href)) return href;
  if (/^[a-z][a-z0-9+.-]*:/i.test(href) || href.startsWith("//")) return null;
  const path = href.replace(/^\.\//, "").replace(/^\/+/, "");
  if (path.split("/").includes("..")) return null;
  return `https://github.com/${owner}/${repo}/blob/HEAD/${path}`;
}

/** Seuls les liens github.com s'ouvrent (permission de l'app) ; les autres restent du texte. */
export const isOpenable = (url: string): boolean => /^https:\/\/github\.com\//i.test(url);

/**
 * Rendu Markdown sûr : HTML brut ignoré, aucune image chargée (aucune requête vers un autre hôte),
 * liens ouverts dans le navigateur externe.
 */
function Markdown({ text, owner, repo }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  return (
    <div className="md" data-testid="markdown">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        skipHtml
        urlTransform={(url) => url}
        components={{
          a: ({ href, children }) => {
            const url = resolveHref(href, owner, repo);
            if (url === null || !isOpenable(url)) {
              return (
                <span className="md-link md-link--off" title={url ?? href ?? ""}>
                  {children}
                </span>
              );
            }
            return (
              <a
                href={url}
                className="md-link"
                title={url}
                onClick={(e) => {
                  e.preventDefault();
                  openUrl(url).catch((err: unknown) => toast.error(`${t("skillsLib.openFailed")} : ${errMsg(err)}`));
                }}
              >
                {children}
              </a>
            );
          },
          img: ({ alt }) => <span className="md-img">{`[${alt ?? t("skillsLib.image")}]`}</span>,
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}

export default Markdown;
