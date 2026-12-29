// SPDX-License-Identifier: Apache-2.0
// C functions over the C++ interface of xatlas. Structures match `ffi` in
// lib.rs.
#include "xatlas.h"

extern "C" {

struct PeltitMesh {
	const float *positions;
	const float *normals;
	const float *uvs;
	const uint32_t *indices;
	const uint32_t *groups;
	uint32_t vertexCount;
	uint32_t indexCount;
};

struct PeltitOptions {
	float maxCost;
	float normalSeamWeight;
	uint32_t iterations;
	uint32_t padding;
	uint32_t resolution;
	float texelsPerUnit;
	uint8_t bruteForce;
};

typedef bool (*PeltitProgress)(uint32_t stage, int32_t percent, void *user);

struct PeltitCall {
	PeltitProgress progress;
	void *user;
};

static bool forward(xatlas::ProgressCategory stage, int percent, void *data)
{
	const PeltitCall *call = static_cast<const PeltitCall *>(data);
	return call->progress(static_cast<uint32_t>(stage), percent, call->user);
}

// Returns 0, or the AddMeshError. `*out` must be freed in either case.
uint32_t peltit_xatlas_generate(const PeltitMesh *mesh, const PeltitOptions *options, PeltitProgress progress, void *user, xatlas::Atlas **out)
{
	xatlas::Atlas *atlas = xatlas::Create();
	*out = atlas;
	PeltitCall call = { progress, user };
	xatlas::SetProgressCallback(atlas, forward, &call);
	xatlas::MeshDecl decl;
	decl.vertexCount = mesh->vertexCount;
	decl.vertexPositionData = mesh->positions;
	decl.vertexPositionStride = 12;
	if (mesh->normals) {
		decl.vertexNormalData = mesh->normals;
		decl.vertexNormalStride = 12;
	}
	if (mesh->uvs) {
		decl.vertexUvData = mesh->uvs;
		decl.vertexUvStride = 8;
	}
	decl.faceMaterialData = mesh->groups;
	decl.indexData = mesh->indices;
	decl.indexCount = mesh->indexCount;
	decl.indexFormat = xatlas::IndexFormat::UInt32;
	const xatlas::AddMeshError error = xatlas::AddMesh(atlas, decl, 1);
	if (error == xatlas::AddMeshError::Success) {
		xatlas::ChartOptions chart;
		chart.maxCost = options->maxCost;
		chart.normalSeamWeight = options->normalSeamWeight;
		chart.maxIterations = options->iterations;
		// Mirrored islands would turn normal maps inside out.
		chart.fixWinding = true;
		xatlas::PackOptions pack;
		pack.padding = options->padding;
		pack.resolution = options->resolution;
		pack.texelsPerUnit = options->texelsPerUnit;
		pack.bruteForce = options->bruteForce != 0;
		// It swaps u and v instead of turning, which mirrors the island.
		pack.rotateCharts = false;
		xatlas::Generate(atlas, chart, pack);
	} else {
		xatlas::AddMeshJoin(atlas);
	}
	xatlas::SetProgressCallback(atlas);
	return static_cast<uint32_t>(error);
}

struct PeltitResult {
	const xatlas::Vertex *vertices;
	const uint32_t *indices;
	uint32_t vertexCount;
	uint32_t indexCount;
	uint32_t width;
	uint32_t height;
	uint32_t pages;
	uint32_t charts;
	float texelsPerUnit;
};

// False when there is no result, for example after a cancel.
bool peltit_xatlas_result(const xatlas::Atlas *atlas, PeltitResult *out)
{
	if (!atlas->meshes || atlas->meshCount != 1)
		return false;
	const xatlas::Mesh &mesh = atlas->meshes[0];
	*out = { mesh.vertexArray, mesh.indexArray, mesh.vertexCount, mesh.indexCount, atlas->width, atlas->height, atlas->atlasCount, atlas->chartCount, atlas->texelsPerUnit };
	return true;
}

void peltit_xatlas_free(xatlas::Atlas *atlas)
{
	xatlas::Destroy(atlas);
}

}
