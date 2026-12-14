import type { AnnotationTag, LiveMarker } from "../api";
import { ANNOTATION_TAGS } from "../lib/annotations";
import { formatTimestamp } from "../format";
import { S } from "../strings";
import { Icon } from "./Icon";

export function TagPicker({ selected, onSelect }: { selected: AnnotationTag; onSelect: (tag: AnnotationTag) => void }) {
  return (
    <div className="tag-picker" role="group" aria-label="Annotation tag">
      {ANNOTATION_TAGS.map((tag) => (
        <button key={tag} className="tag-option" type="button" aria-pressed={tag === selected} onClick={() => onSelect(tag)}>
          {S.annotationTags[tag]}
        </button>
      ))}
    </div>
  );
}

export function MarkerList({ markers, onJump, onRemove }: {
  markers: LiveMarker[];
  onJump?: (marker: LiveMarker) => void;
  onRemove?: (id: string) => void;
}) {
  return (
    <ul className="marker-list">
      {markers.map((marker) => {
        const label = (
          <>
            <span className="mono">{formatTimestamp(marker.time)}</span>
            <span className="annotation-badge">{S.annotationTags[marker.tag]}</span>
            {marker.label && <span className="marker-label">{marker.label}</span>}
          </>
        );
        return (
          <li key={marker.id} className="marker-item">
            {onJump ? <button className="marker-link" onClick={() => onJump(marker)}>{label}</button> : <span className="marker-link">{label}</span>}
            {onRemove && (
              <button className="icon-btn small" aria-label={S.removeMark} title={S.removeMark}
                onClick={() => onRemove(marker.id)}><Icon name="close" size={13} /></button>
            )}
          </li>
        );
      })}
    </ul>
  );
}
