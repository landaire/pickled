"""Download or produce real-world pickles for the `mem_compare` example.

Usage: python3 download_real_world_pickles.py [output-dir]   (default: target/memdata)

Pickles go to <output-dir>/real_world, downloaded archives to
<output-dir>/downloads. Existing files are skipped, so reruns are cheap. The
script itself needs only the standard library. Pickles that must be produced
by third-party libraries are made under a venv at <output-dir>/venv, which the
script creates and populates with pip; nothing is installed elsewhere. The
venv inherits the running interpreter, which must be able to load manylinux
wheels (numpy, scipy): use the distribution's python3, not a Nix one.

Inputs (about 215 MB of downloads plus about 70 MB of wheels for the venv):

- nltk_averaged_perceptron_tagger.pickle: NLTK's English POS tagger, a tuple
  of nested dicts (feature -> tag -> weight), tag dict, and class set.
  https://raw.githubusercontent.com/nltk/nltk_data/gh-pages/packages/taggers/averaged_perceptron_tagger.zip
  (2.5 MB), member averaged_perceptron_tagger/averaged_perceptron_tagger.pickle.
- nltk_punkt_english.pickle: NLTK's Punkt sentence tokenizer for English, an
  instance of nltk.tokenize.punkt.PunktSentenceTokenizer holding sets and a
  collections.defaultdict. Needs --replace-globals.
  https://raw.githubusercontent.com/nltk/nltk_data/gh-pages/packages/tokenizers/punkt.zip
  (13.9 MB), member punkt/PY3/english.pickle.
- nltk_maxent_ne_chunker.pickle: NLTK's named-entity chunker, nested class
  instances around a MaxentClassifier with a numpy weight array and a large
  feature-encoding dict.
  https://raw.githubusercontent.com/nltk/nltk_data/gh-pages/packages/chunkers/maxent_ne_chunker.zip
  (13.4 MB), member maxent_ne_chunker/PY3/english_ace_multiclass.pickle.
- cifar10_test_batch.pickle: CIFAR-10 test batch, a Python 2 dict holding a
  10000x3072 uint8 numpy array, labels, and file names. Needs --replace-globals.
  https://www.cs.toronto.edu/~kriz/cifar-10-python.tar.gz (170 MB), member
  cifar-10-batches-py/test_batch.
- networkx_email_enron.pickle: networkx.Graph of the SNAP Enron email network
  (36,692 nodes, 183,831 edges), pickled with networkx. An undirected graph
  stores each edge's attribute dict once and references it from both
  endpoints, so the pickle is dominated by shared references.
  https://snap.stanford.edu/data/email-Enron.txt.gz (1.1 MB).
- sklearn_tfidf_20newsgroups.pickle: scikit-learn TfidfVectorizer fitted on
  the 20 Newsgroups training set: a ~130,000-entry vocabulary dict, an idf
  numpy array, and the estimator's parameters. Needs --replace-globals.
  20 Newsgroups comes from sklearn.datasets.fetch_20newsgroups, which
  downloads https://ndownloader.figshare.com/files/5975967 (14 MB).
"""

import os
import shutil
import subprocess
import sys
import tarfile
import urllib.request
import zipfile

NLTK = "https://raw.githubusercontent.com/nltk/nltk_data/gh-pages/packages"
CIFAR10 = "https://www.cs.toronto.edu/~kriz/cifar-10-python.tar.gz"
ENRON = "https://snap.stanford.edu/data/email-Enron.txt.gz"
VENV_PACKAGES = ["networkx", "scikit-learn"]


def download(url, path):
    if os.path.exists(path):
        return path

    print(f"downloading {url}")
    partial = path + ".part"
    with urllib.request.urlopen(url) as response, open(partial, "wb") as f:
        shutil.copyfileobj(response, f)
    os.replace(partial, path)

    return path


def write_atomically(path, data):
    partial = path + ".part"
    with open(partial, "wb") as f:
        f.write(data)
    os.replace(partial, path)
    print(f"{path}: {len(data)} bytes")


def from_zip(downloads, dest, url, member):
    if os.path.exists(dest):
        return

    archive = download(url, os.path.join(downloads, os.path.basename(url)))
    with zipfile.ZipFile(archive) as z:
        write_atomically(dest, z.read(member))


def from_tar(downloads, dest, url, member):
    if os.path.exists(dest):
        return

    archive = download(url, os.path.join(downloads, os.path.basename(url)))
    with tarfile.open(archive) as t:
        write_atomically(dest, t.extractfile(member).read())


def venv_python(root):
    venv = os.path.join(root, "venv")
    python = os.path.join(venv, "bin", "python")
    if not os.path.exists(python):
        subprocess.run([sys.executable, "-m", "venv", venv], check=True)
    # Cheap once satisfied, and repairs a venv left half-installed.
    subprocess.run([python, "-m", "pip", "install", "--quiet", *VENV_PACKAGES], check=True)

    return python


def produced(root, dest, producer, *args):
    """Run `producer` from this file under the venv python to write `dest`."""
    if os.path.exists(dest):
        return

    python = venv_python(root)
    subprocess.run([python, os.path.abspath(__file__), "--produce", producer, dest, *args], check=True)
    print(f"{dest}: {os.path.getsize(dest)} bytes")


def produce_networkx_enron(dest, edge_list):
    import gzip
    import pickle

    import networkx

    with gzip.open(edge_list, "rt") as f:
        graph = networkx.read_edgelist(f, nodetype=int, comments="#")
    with open(dest + ".part", "wb") as f:
        pickle.dump(graph, f)
    os.replace(dest + ".part", dest)


def produce_sklearn_tfidf(dest, data_home):
    import pickle

    from sklearn.datasets import fetch_20newsgroups
    from sklearn.feature_extraction.text import TfidfVectorizer

    corpus = fetch_20newsgroups(data_home=data_home, subset="train")
    vectorizer = TfidfVectorizer().fit(corpus.data)
    with open(dest + ".part", "wb") as f:
        pickle.dump(vectorizer, f)
    os.replace(dest + ".part", dest)


PRODUCERS = {
    "networkx_enron": produce_networkx_enron,
    "sklearn_tfidf": produce_sklearn_tfidf,
}


def main():
    if sys.argv[1:2] == ["--produce"]:
        PRODUCERS[sys.argv[2]](*sys.argv[3:])
        return

    root = sys.argv[1] if len(sys.argv) > 1 else os.path.join("target", "memdata")
    out = os.path.join(root, "real_world")
    downloads = os.path.join(root, "downloads")
    os.makedirs(out, exist_ok=True)
    os.makedirs(downloads, exist_ok=True)

    from_zip(
        downloads,
        os.path.join(out, "nltk_averaged_perceptron_tagger.pickle"),
        f"{NLTK}/taggers/averaged_perceptron_tagger.zip",
        "averaged_perceptron_tagger/averaged_perceptron_tagger.pickle",
    )
    from_zip(
        downloads,
        os.path.join(out, "nltk_punkt_english.pickle"),
        f"{NLTK}/tokenizers/punkt.zip",
        "punkt/PY3/english.pickle",
    )
    from_zip(
        downloads,
        os.path.join(out, "nltk_maxent_ne_chunker.pickle"),
        f"{NLTK}/chunkers/maxent_ne_chunker.zip",
        "maxent_ne_chunker/PY3/english_ace_multiclass.pickle",
    )
    from_tar(
        downloads,
        os.path.join(out, "cifar10_test_batch.pickle"),
        CIFAR10,
        "cifar-10-batches-py/test_batch",
    )

    enron = download(ENRON, os.path.join(downloads, os.path.basename(ENRON)))
    produced(root, os.path.join(out, "networkx_email_enron.pickle"), "networkx_enron", enron)
    produced(
        root,
        os.path.join(out, "sklearn_tfidf_20newsgroups.pickle"),
        "sklearn_tfidf",
        os.path.join(downloads, "sklearn"),
    )


if __name__ == "__main__":
    main()
