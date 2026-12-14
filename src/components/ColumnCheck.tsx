import { useEffect, useRef } from "react";

/** Case d'en-tête de colonne : coche/décoche tout, indéterminée si partiellement cochée. */
export default function ColumnCheck({
  checked,
  total,
  label,
  disabled,
  onToggle,
}: {
  /** Nombre de lignes modifiables déjà cochées. */
  checked: number;
  /** Nombre de lignes modifiables (les verrouillées sont exclues par l'appelant). */
  total: number;
  label: string;
  disabled?: boolean;
  /** Nouvel état voulu pour toute la colonne. */
  onToggle: (next: boolean) => void;
}) {
  const ref = useRef<HTMLInputElement>(null);
  const full = total > 0 && checked === total;
  const partial = checked > 0 && checked < total;
  useEffect(() => {
    if (ref.current !== null) ref.current.indeterminate = partial;
  }, [partial]);
  return (
    <input
      ref={ref}
      type="checkbox"
      className="col-check"
      checked={full}
      disabled={disabled === true || total === 0}
      aria-label={label}
      title={label}
      onChange={() => onToggle(!full)}
    />
  );
}
