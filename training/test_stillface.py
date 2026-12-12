"""Checks for stillface.py that need no models or datasets: python3 training/test_stillface.py"""
import os
import sys
import tempfile

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stillface as sf  # noqa: E402


def people(n_people, per, spread, dim=512, seed=0):
    rng = np.random.default_rng(seed)
    centers = sf.normalize(rng.normal(size=(n_people, dim)))
    vecs, ids = [], []
    for p, c in enumerate(centers):
        noise = rng.normal(size=(per, dim)) * spread / np.sqrt(dim)
        vecs.append(sf.normalize(c + noise))
        ids += [p] * per
    return np.concatenate(vecs), np.array(ids)


def test_similarity_recovers_a_known_transform():
    m = np.array([[1.2, -0.9, 10.0], [0.9, 1.2, -4.0]])
    dst = sf.ARCFACE @ m[:, :2].T + m[:, 2]
    assert np.allclose(sf.similarity(sf.ARCFACE, dst), m, atol=1e-3)


def test_grouping_finds_each_person_once():
    vecs, ids = people(30, 15, spread=0.7)
    m = sf.grouping_metrics(sf.group_faces(vecs), ids)
    assert m["split_rate"] == 0 and m["merge_rate"] == 0 and m["coverage"] > 0.95, m


def test_a_person_split_across_chunks_reunites():
    rng = np.random.default_rng(1)
    a = sf.normalize(rng.normal(size=512))
    b = sf.normalize(0.75 * a + 0.66 * sf.normalize(rng.normal(size=512)))  # cos(a, b) ~ 0.75
    near = lambda c: sf.normalize(c + rng.normal(size=(4, 512)) * 0.02)  # noqa: E731
    others, _ = people(4, 4, spread=0.1, seed=5)
    # Two HDBSCAN chunks of 12: person X looks like `a` in the first and like `b` in the second.
    vecs = np.concatenate([near(a), others[:8], near(b), others[8:]])
    ids = np.array([0] * 4 + [1] * 4 + [2] * 4 + [0] * 4 + [3] * 4 + [4] * 4)
    joined = sf.grouping_metrics(sf.group_faces(vecs, max_cluster=12), ids)
    strict = sf.grouping_metrics(sf.group_faces(vecs, t={**sf.TUNING, "merge": 0.8, "join": 0.8}, max_cluster=12), ids)
    assert joined["split_rate"] == 0 and joined["groups"] == 5, joined
    assert strict["split_rate"] == 0.2 and strict["groups"] == 6, strict


def test_faces_of_one_photo_never_share_a_group():
    vecs, ids = people(1, 8, spread=0.3)
    photos = np.array([0, 0, 1, 1, 2, 2, 3, 3])
    labels = sf.group_faces(vecs, photos=photos)
    for p in set(photos):
        grouped = labels[(photos == p) & (labels >= 0)]
        assert len(set(grouped)) == len(grouped)


def test_poor_faces_join_but_never_seed():
    # HDBSCAN never returns a whole chunk as one cluster, so two good people seed groups here.
    vecs, ids = people(3, 6, spread=0.5)
    good = np.array([True] * 12 + [False] * 6)
    labels = sf.group_faces(vecs, good=good)
    assert (labels[12:] == -1).all() and (labels[:12] >= 0).all(), labels


def test_metrics_count_splits_and_merges():
    ids = np.array([0, 0, 0, 0, 0, 0, 1, 1, 1, 2, 2, 2])
    labels = np.array([0, 0, 0, 1, 1, 1, 2, 2, 2, 2, 2, 2])
    m = sf.grouping_metrics(labels, ids)
    assert abs(m["split_rate"] - 1 / 3) < 1e-9 and m["merge_rate"] == 1 / 3 and m["groups"] == 3, m


def test_recordio_round_trip():
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, "train.rec")
        sf.write_rec(path, [(3, b"abc"), (7, b"defgh")])
        r = sf.RecReader(path)
        assert r.image_indices() == [1, 2]
        assert r.label(2) == 7 and r.read(1)[1] == b"abc"


def test_wider_ap_is_perfect_for_exact_boxes():
    from scipy.io import savemat

    with tempfile.TemporaryDirectory() as d:
        boxes = np.array([[10, 10, 50, 60], [100, 100, 20, 20]], float)
        def cell(x):  # a 1x1 MATLAB cell holding x
            c = np.empty((1, 1), dtype=object)
            c[0, 0] = x
            return c

        savemat(os.path.join(d, "wider_face_val.mat"), {
            "event_list": cell("0--Parade"),
            "file_list": cell(cell("img_1")),
            "face_bbx_list": cell(cell(boxes)),
        })
        for s in ("easy", "medium", "hard"):
            savemat(os.path.join(d, f"wider_{s}_val.mat"), {"gt_list": cell(cell(np.array([[1.0], [2.0]])))})
        preds = {"0--Parade/img_1": np.c_[boxes, [0.9, 0.8]]}
        ap = sf.wider_ap(preds, d)
        assert all(abs(v - 1) < 1e-6 for v in ap.values()), ap


def test_manifest_rejects_unknown_thresholds():
    with tempfile.NamedTemporaryFile() as f:
        f.write(b"x")
        f.flush()
        m = sf.make_manifest("v1", {"w.onnx": f.name}, {"merge": 0.62}, "https://example.org/{file}")
        assert m["thresholds"] == {"merge": 0.62} and m["size"] == {"w.onnx": 1}
        assert sf.tuning(m)["merge"] == 0.62 and sf.tuning(m)["join"] == 0.6
        try:
            sf.make_manifest("v1", {"w.onnx": f.name}, {"mrege": 0.6})
        except ValueError:
            return
        raise AssertionError("typo accepted")


if __name__ == "__main__":
    tests = [v for k, v in sorted(globals().items()) if k.startswith("test_")]
    for t in tests:
        t()
        print("ok", t.__name__)
