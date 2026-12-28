// SPDX-License-Identifier: Apache-2.0

// Puts together what PeltIt wrote: sets up the textures, makes the materials
// and gives them to the meshes. It runs by itself when the files change, and
// from the menu Tools > PeltIt > Update materials.

using System;
using System.IO;
using System.Linq;
using UnityEditor;
using UnityEngine;

namespace PeltIt
{
    [Serializable]
    internal class Held
    {
        public string channel;
        public string at;
        public bool invert;
    }

    [Serializable]
    internal class Told
    {
        public int set;
        public string file;
        public bool srgb;
        public bool normal;
        public Held[] holds;

        public bool Has(string channel)
        {
            return holds.Any(h => h.channel == channel);
        }
    }

    [Serializable]
    internal class Asset
    {
        public string name;
        public Told[] textures;
        public string[] meshes;
        public string[] materials;
        public string[] slots;
        public bool flip_y;
        public bool hdrp;
    }

    internal class Importer : AssetPostprocessor
    {
        private const string End = ".peltit.json";

        private static void OnPostprocessAllAssets(
            string[] imported, string[] deleted, string[] moved, string[] movedFrom)
        {
            var files = imported.Where(p => p.EndsWith(End)).ToArray();
            if (files.Length > 0)
            {
                // Not in the middle of an import.
                EditorApplication.delayCall += () => Array.ForEach(files, Build);
            }
        }

        [MenuItem("Tools/PeltIt/Update materials")]
        private static void BuildAll()
        {
            foreach (var path in AssetDatabase.GetAllAssetPaths().Where(p => p.EndsWith(End)))
            {
                Build(path);
            }
        }

        private static void Build(string path)
        {
            var asset = JsonUtility.FromJson<Asset>(File.ReadAllText(path));
            var root = Path.GetDirectoryName(path).Replace('\\', '/');
            foreach (var told in asset.textures)
            {
                SetUp(root + "/" + told.file, told, asset);
            }
            var name = asset.hdrp ? "HDRP/Lit" : "Universal Render Pipeline/Lit";
            var shader = Shader.Find(name);
            if (shader == null)
            {
                Debug.LogError("PeltIt: this project has no shader " + name);
                return;
            }
            var materials = asset.materials
                .Select((file, i) => Make(root, file, i, asset, shader))
                .ToArray();
            for (var i = 0; i < asset.meshes.Length && materials.Length > 0; i++)
            {
                var material = materials[Math.Min(i, materials.Length - 1)];
                Dress(root + "/" + asset.meshes[i], material, asset.slots);
            }
            AssetDatabase.SaveAssets();
        }

        private static void SetUp(string path, Told told, Asset asset)
        {
            if (!(AssetImporter.GetAtPath(path) is TextureImporter importer))
            {
                return;
            }
            var type = told.normal ? TextureImporterType.NormalMap : TextureImporterType.Default;
            var flip = told.normal && asset.flip_y;
            if (importer.textureType == type && importer.sRGBTexture == told.srgb
                && importer.flipGreenChannel == flip && importer.maxTextureSize >= 8192)
            {
                return;
            }
            importer.textureType = type;
            importer.sRGBTexture = told.srgb;
            importer.flipGreenChannel = flip;
            importer.maxTextureSize = 8192;
            importer.SaveAndReimport();
        }

        private static Material Make(string root, string file, int set, Asset asset, Shader shader)
        {
            var path = root + "/" + file + ".mat";
            var material = AssetDatabase.LoadAssetAtPath<Material>(path);
            if (material == null)
            {
                Folder(Path.GetDirectoryName(path).Replace('\\', '/'));
                material = new Material(shader);
                AssetDatabase.CreateAsset(material, path);
            }
            material.shader = shader;
            foreach (var told in asset.textures.Where(t => t.set == set))
            {
                var texture = AssetDatabase.LoadAssetAtPath<Texture2D>(root + "/" + told.file);
                if (asset.hdrp)
                {
                    PutHdrp(material, told, texture);
                }
                else
                {
                    PutUrp(material, told, texture);
                }
            }
            EditorUtility.SetDirty(material);
            return material;
        }

        private static void PutUrp(Material material, Told told, Texture2D texture)
        {
            if (told.Has("base_color"))
            {
                material.SetTexture("_BaseMap", texture);
                material.SetColor("_BaseColor", Color.white);
            }
            else if (told.normal)
            {
                material.SetTexture("_BumpMap", texture);
                material.EnableKeyword("_NORMALMAP");
            }
            else if (told.Has("metallic"))
            {
                material.SetTexture("_MetallicGlossMap", texture);
                material.SetFloat("_Smoothness", 1f);
                material.EnableKeyword("_METALLICSPECGLOSSMAP");
            }
            else if (told.Has("ao"))
            {
                material.SetTexture("_OcclusionMap", texture);
                material.EnableKeyword("_OCCLUSIONMAP");
            }
            else if (told.Has("emissive"))
            {
                material.SetTexture("_EmissionMap", texture);
                material.SetColor("_EmissionColor", Color.white);
                material.EnableKeyword("_EMISSION");
                material.globalIlluminationFlags = MaterialGlobalIlluminationFlags.BakedEmissive;
            }
        }

        private static void PutHdrp(Material material, Told told, Texture2D texture)
        {
            if (told.Has("base_color"))
            {
                material.SetTexture("_BaseColorMap", texture);
                material.SetColor("_BaseColor", Color.white);
            }
            else if (told.normal)
            {
                material.SetTexture("_NormalMap", texture);
                material.EnableKeyword("_NORMALMAP");
                material.EnableKeyword("_NORMALMAP_TANGENT_SPACE");
            }
            else if (told.Has("metallic"))
            {
                material.SetTexture("_MaskMap", texture);
                material.EnableKeyword("_MASKMAP");
            }
            else if (told.Has("emissive"))
            {
                material.SetTexture("_EmissiveColorMap", texture);
                material.SetColor("_EmissiveColor", Color.white);
                material.EnableKeyword("_EMISSIVE_COLOR_MAP");
            }
        }

        private static void Dress(string path, Material material, string[] slots)
        {
            if (!(AssetImporter.GetAtPath(path) is ModelImporter importer))
            {
                // GLB is read by a package, which has settings of its own.
                return;
            }
            // The normals were baked against these.
            importer.importNormals = ModelImporterNormals.Import;
            importer.importTangents = ModelImporterTangents.CalculateMikk;
            foreach (var slot in slots)
            {
                var id = new AssetImporter.SourceAssetIdentifier(typeof(Material), slot);
                importer.AddRemap(id, material);
            }
            importer.SaveAndReimport();
        }

        private static void Folder(string path)
        {
            if (AssetDatabase.IsValidFolder(path))
            {
                return;
            }
            var parent = Path.GetDirectoryName(path).Replace('\\', '/');
            Folder(parent);
            AssetDatabase.CreateFolder(parent, Path.GetFileName(path));
        }
    }
}
