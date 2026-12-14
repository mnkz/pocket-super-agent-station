import { useTranslation } from "react-i18next";
import RecipeCard, { SavedRecipes } from "./RecipeCard";
import { useRecipeRun } from "../hooks/recipes";

interface Props {
  projectId: number;
  onOpenTerminal: (sessionId: number) => void;
}

/** Onglet Missions : recette en cours du projet (vue large) et recettes enregistrées. */
function RecipesSection({ projectId, onOpenTerminal }: Props) {
  const { t } = useTranslation();
  const run = useRecipeRun(projectId);
  return (
    <section className="recipes-section" aria-label={t("recipes.running")}>
      {run !== null && (
        <>
          <h3 className="recipes-h">{t("recipes.running")}</h3>
          <ul className="recipes-list">
            <RecipeCard projectId={projectId} wide onOpenTerminal={onOpenTerminal} />
          </ul>
        </>
      )}
      <SavedRecipes />
    </section>
  );
}

export default RecipesSection;
